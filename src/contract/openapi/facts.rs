//! The aligned fact walk: one pass over both documents' operations.

use super::components::DeprecationMemo;
use super::components::{
    DeprecationsSeen, append_deprecation_facts, component_deprecation_facts, component_fact,
    deprecation_values, use_deprecations,
};
use super::extensions::extensions_value;
use super::pagination::{PAGINATION_CONTROLS, SWAGGER_CONSTRAINT_SUFFIXES};
use super::pagination::{pagination, pagination_inputs_equal, pagination_strength};
use super::pointers::{
    PointerKey, as_read_presence, collect_ref_target_names, compatible_enum_presence,
    compatible_presence, is_schema_deprecation_pointer, is_schema_keyword_pointer, pointer_key,
    schema_has_deprecated_key, value_change_presence,
};
use super::removal::{body_argument_id, first_body_name, media_body_name};
use super::surface::{escape, native, operation_coordinate, operation_root, schema_value};
use super::{method_lower, verdict};
use crate::contract::*;
use crate::diff::align::{Targets, align_schemas};
use crate::diff::{self, Location, ValueChange, ValueChangeKind};
use crate::resolve::{PairResolver, RefEdge, schema_contains_ref, schema_json, schemas_identical};
use crate::{ApiDocumentation, Endpoint};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Where the documents wrote a boolean schema: canonicalisation turns a
/// schema-position `true`/`false` into `{}`/`{"not": {}}` for comparison, but a fact
/// reports the value the document wrote (#167). `root` has its unions paired
/// ([`diff::align`]), where a pointer can name a member by its index in either list.
///
/// All of them are found in one pass, when the first is asked for: a change is
/// looked up, never searched for.
struct WrittenBools<'v> {
    root: &'v Value,
    /// The booleans by the hash of the path to them.
    found: OnceCell<HashSet<(u64, bool)>>,
}

impl<'v> WrittenBools<'v> {
    fn new(root: &'v Value) -> Self {
        let found = OnceCell::new();
        WrittenBools { root, found }
    }

    /// The hash of the path `token` below the one with the hash `parent`.
    fn below(parent: u64, token: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        (parent, token).hash(&mut hasher);
        hasher.finish()
    }

    fn collect(value: &Value, at: u64, found: &mut HashSet<(u64, bool)>) {
        match value {
            Value::Bool(written) => {
                found.insert((at, *written));
            }
            Value::Array(items) => {
                for (index, item) in items.iter().enumerate() {
                    Self::collect(item, Self::below(at, &index.to_string()), found);
                }
            }
            Value::Object(map) => {
                for (key, child) in map {
                    let below = Self::below(at, key);
                    if diff::align::aligned(key, child).is_none() {
                        Self::collect(child, below, found);
                        continue;
                    }
                    for (member, child) in diff::align::members(key, child) {
                        // A schema that was a member of a union is reported at its
                        // own pointer.
                        let at = member
                            .and_then(|member| member.index())
                            .map_or(at, |index| Self::below(below, &index.to_string()));
                        Self::collect(child, at, found);
                    }
                }
            }
            _ => {}
        }
    }

    fn contains(&self, pointer: &str, written: bool) -> bool {
        let found = self.found.get_or_init(|| {
            let mut found = HashSet::new();
            Self::collect(self.root, 0, &mut found);
            found
        });
        let tokens = pointer.split('/').skip(1);
        let at = tokens.fold(0, |at, token| {
            Self::below(at, &crate::utils::decode_json_pointer_token(token))
        });
        found.contains(&(at, written))
    }
}

/// Restores the written boolean spelling in a presence envelope when the
/// canonical comparison value is its assertion-equivalent object form.
fn restore_written_bool(mut presence: Value, root: &WrittenBools, pointer: &str) -> Value {
    if presence["present"] != true {
        return presence;
    }
    let written = match presence.get("value") {
        Some(Value::Object(map)) if map.is_empty() => true,
        Some(Value::Object(map))
            if map.len() == 1
                && matches!(map.get("not"), Some(Value::Object(inner)) if inner.is_empty()) =>
        {
            false
        }
        _ => return presence,
    };
    if root.contains(pointer, written) {
        presence["value"] = json!(written);
    }
    presence
}

pub(super) fn schema_kind(change: &ValueChange, argument: bool) -> ChangeKind {
    let added = matches!(change.kind, ValueChangeKind::Added(_));
    match diff::locate(&change.pointer) {
        Location::Property => {
            if added {
                ChangeKind::FieldAdded
            } else if matches!(change.kind, ValueChangeKind::Removed(_)) {
                ChangeKind::FieldRemoved
            } else {
                ChangeKind::FieldTypeChanged
            }
        }
        Location::Type => {
            if argument {
                ChangeKind::ArgumentTypeChanged
            } else {
                ChangeKind::FieldTypeChanged
            }
        }
        Location::RequiredElement => ChangeKind::FieldRequiredChanged,
        Location::EnumElement => {
            if added {
                ChangeKind::EnumValueAdded
            } else {
                ChangeKind::EnumValueRemoved
            }
        }
        Location::Nullable => ChangeKind::NullabilityChanged,
        _ => {
            if change.pointer.ends_with("/default") {
                ChangeKind::DefaultChanged
            } else {
                ChangeKind::ConstraintChanged
            }
        }
    }
}

/// Maps a `ve2_` use entity ID (`Argument` or `Result`) to its containing
/// operation's `(path, lowercase method)`.
pub(super) type UseOperationMap = HashMap<String, (String, String)>;

/// For each legacy `diff.changes` row, the indices in the final v2 `changes`
/// vector of the facts emitted directly from it (or, for a skipped
/// deprecation-pointer row, the matching `DeprecatedChanged` fallback facts).
/// Indices never move: later passes mutate facts in place without reordering
/// or removing them, and IDs are resolved from the final slice only when read.
pub(crate) type LegacyFactMap = Vec<Vec<usize>>;

/// The fact passes of [`diff_from`] directly over the IR (`old_endpoints` has
/// moved operations re-keyed to their new path), without constructing full
/// [`Contract`] surfaces. Returns `(changes, use_id -> (path, method_lower),
/// legacy_fact_map)`.
pub(super) fn compare_aligned(
    old: &ApiDocumentation,
    old_endpoints: &[Endpoint],
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    moved: &HashMap<(&str, &str), &str>,
) -> anyhow::Result<(Vec<Change>, UseOperationMap, LegacyFactMap)> {
    // Endpoint lookup for each legacy change: old spec first, then new.
    let mut by_key: HashMap<(&str, &str), &Endpoint> =
        HashMap::with_capacity(old_endpoints.len() + new.endpoints.len());
    for e in old_endpoints.iter().chain(&new.endpoints) {
        by_key
            .entry((e.method.as_str(), e.path.as_str()))
            .or_insert(e);
    }
    let new_by_key: HashMap<(&str, &str), &Endpoint> = new
        .endpoints
        .iter()
        .map(|e| ((e.method.as_str(), e.path.as_str()), e))
        .collect();
    let new_by_op_key: HashMap<(&str, Cow<'_, str>), &Endpoint> = new
        .endpoints
        .iter()
        .map(|e| ((e.path.as_str(), method_lower(&e.method)), e))
        .collect();
    let moved_destinations: HashSet<(&str, &str)> = moved
        .iter()
        .map(|(&(method, _), &to)| (method, to))
        .collect();

    let mut changes = vec![];
    let mut shared_details = diff::json::SharedDetails::default();
    let mut legacy_fact_map: LegacyFactMap = vec![Vec::new(); legacy.changes.len()];
    let mut use_id_cache: HashMap<&diff::SchemaUse, String> = HashMap::new();
    let mut use_ops: HashMap<String, (String, String)> = HashMap::new();
    // (component.old, schema pointer) -> one slot per index-eligible legacy edit, in legacy order.
    // `Some(id)` only for a normal emitted component fact; `None` for deprecation, fail-closed or
    // pointer-target entries that still populate the severity index.
    type CapturedIds<'l> = HashMap<(&'l str, &'l str), Vec<Option<String>>>;
    let mut captured_ids: CapturedIds<'_> = HashMap::new();

    for (legacy_index, change) in legacy.changes.iter().enumerate() {
        use diff::ChangeKind as K;
        if let K::ComponentSchemaChanged {
            component,
            direction,
            change: value,
            negated,
            fail_closed,
            uses,
        } = &change.kind
        {
            let own_edit = component.old == component.new
                && !is_schema_keyword_pointer(&value.pointer, "$ref");
            let mut emitted_id = None;
            let start = changes.len();
            // Deprecation under keywords the legacy canonicalizer does not
            // walk is reported by the independent type facts.
            if !is_schema_deprecation_pointer(&value.pointer) {
                // A pointer target is not an entity (#167): its change is one
                // fact per reaching use, so it cannot be born unresolved.
                let pointer_target = resolver.old.is_pointer(&component.old)
                    || resolver.new.is_pointer(&component.new);
                let facts = component_fact(
                    component,
                    *direction,
                    *negated,
                    *fail_closed,
                    value,
                    uses,
                    diff::severity(change),
                    pointer_target,
                    &mut use_id_cache,
                    &mut use_ops,
                );
                if !pointer_target && fail_closed.is_none() && own_edit {
                    debug_assert_eq!(facts.len(), 1);
                    emitted_id = facts.first().map(|fact| fact.id.clone());
                }
                changes.extend(facts);
            }
            legacy_fact_map[legacy_index] = (start..changes.len()).collect();
            if own_edit {
                captured_ids
                    .entry((component.old.as_str(), value.pointer.as_str()))
                    .or_default()
                    .push(emitted_id);
            }
            continue;
        }
        let (record_kind, mut details) = shared_details.kind_and_details(&change.kind, |details| {
            Details::from(Value::Object(Arc::unwrap_or_clone(details.0)))
        });
        let e = *by_key
            .get(&(
                change.endpoint.method.as_str(),
                change.endpoint.path.as_str(),
            ))
            .expect("diff endpoint exists");
        let root = operation_coordinate(e);
        let mut subject = entity_id(Format::Openapi, EntityKind::Operation, &root);
        let mut parameter_in = None;
        let mut status = None;
        let mut pointer = String::new();
        let mut resolved = false;
        let kind = match &change.kind {
            K::EndpointAdded => ChangeKind::OperationAdded,
            K::EndpointMoved { from, .. } => {
                details["from_operation"] = json!(entity_id(
                    Format::Openapi,
                    EntityKind::Operation,
                    &operation_root(&from.path, &from.method),
                ));
                ChangeKind::OperationMoved
            }
            K::EndpointRemoved { .. } => ChangeKind::OperationRemoved,
            K::OperationIdChanged { .. } => ChangeKind::OperationRenamed,
            K::DeprecatedChanged { .. } => ChangeKind::DeprecatedChanged,
            K::SecurityChanged { .. } => ChangeKind::SecurityChanged,
            K::ParameterAdded { name, location, .. }
            | K::ParameterRemoved { name, location }
            | K::ParameterRequiredChanged { name, location, .. }
            | K::ParameterSchemaChanged { name, location, .. } => {
                parameter_in = Some(location.clone());
                subject = entity_id(
                    Format::Openapi,
                    EntityKind::Argument,
                    &format!("{root}/arguments/{}/{}", escape(location), escape(name)),
                );
                match &change.kind {
                    K::ParameterAdded { .. } => ChangeKind::ArgumentAdded,
                    K::ParameterRemoved { .. } => ChangeKind::ArgumentRemoved,
                    K::ParameterRequiredChanged { .. } => ChangeKind::ArgumentRequiredChanged,
                    K::ParameterSchemaChanged { change, .. } => {
                        // `deprecated` under keywords the legacy canonicalizer
                        // does not walk (`if`/`then`/`else`) is a deprecation
                        // fact from the supplemental pass, not a constraint.
                        if is_schema_deprecation_pointer(&change.pointer) {
                            continue;
                        }
                        pointer = change.pointer.clone();
                        resolved = true;
                        schema_kind(change, true)
                    }
                    _ => unreachable!(),
                }
            }
            K::ParameterLocationChanged { .. } => ChangeKind::WireIdentityChanged,
            K::ResponseAdded { status: s } | K::ResponseRemoved { status: s } => {
                status = Some(s.clone());
                subject = entity_id(
                    Format::Openapi,
                    EntityKind::Result,
                    &format!("{root}/results/{}", escape(s)),
                );
                if matches!(change.kind, K::ResponseAdded { .. }) {
                    ChangeKind::ResultAdded
                } else {
                    ChangeKind::ResultRemoved
                }
            }
            K::RequestSchemaChanged {
                change, media_type, ..
            } => {
                if is_schema_deprecation_pointer(&change.pointer) {
                    continue;
                }
                // The body argument of the media type compared (#154), else
                // the first `in: body` parameter.
                parameter_in = Some("body".into());
                pointer = change.pointer.clone();
                resolved = true;
                let name = match media_type {
                    Some(media_type) => media_body_name(e, media_type),
                    None => first_body_name(e),
                };
                if let Some(name) = name {
                    subject = body_argument_id(e, name);
                }
                schema_kind(change, true)
            }
            // A request media type is a body argument of its own in the
            // surface (`requestBody (TYPE)`): the old side's for a removal,
            // the new side's for an addition.
            K::RequestMediaTypeRemoved { media_type } | K::RequestMediaTypeAdded { media_type } => {
                parameter_in = Some("body".into());
                let removed = matches!(change.kind, K::RequestMediaTypeRemoved { .. });
                let side = if removed {
                    e
                } else {
                    new_by_key
                        .get(&(e.method.as_str(), e.path.as_str()))
                        .copied()
                        .unwrap_or(e)
                };
                if let Some(name) = media_body_name(side, media_type) {
                    subject = body_argument_id(side, name);
                }
                if removed {
                    ChangeKind::ArgumentRemoved
                } else {
                    ChangeKind::ArgumentAdded
                }
            }
            // A response media type is a variant of the status's result,
            // named in details (#154).
            K::ResponseMediaTypeRemoved { status: s, .. }
            | K::ResponseMediaTypeAdded { status: s, .. } => {
                status = Some(s.clone());
                subject = entity_id(
                    Format::Openapi,
                    EntityKind::Result,
                    &format!("{root}/results/{}", escape(s)),
                );
                if matches!(change.kind, K::ResponseMediaTypeRemoved { .. }) {
                    ChangeKind::ResultRemoved
                } else {
                    ChangeKind::ResultAdded
                }
            }
            K::ComponentSchemaChanged { .. } => unreachable!("handled above"),
            K::ResponseSchemaChanged {
                status: s, change, ..
            } => {
                if is_schema_deprecation_pointer(&change.pointer) {
                    continue;
                }
                status = Some(s.clone());
                subject = entity_id(
                    Format::Openapi,
                    EntityKind::Result,
                    &format!("{root}/results/{}", escape(s)),
                );
                pointer = change.pointer.clone();
                resolved = true;
                schema_kind(change, false)
            }
        };
        let mut c = Change {
            id: String::new(),
            subject,
            kind,
            severity: verdict(diff::severity(change)),
            impacts: vec!["source".into()],
            native: native(Some(e), &pointer, parameter_in, status, resolved),
            native_kind: match diff::fail_closed_of(&change.kind) {
                Some(reason) => reason.native_kind().into(),
                None => record_kind.as_str().into(),
            },
            details,
            uses: Vec::new(),
            same_edit_as: Vec::new(),
            extensions: None,
            accepted: false,
            accept_reason: None,
        };
        c.refresh_id();
        let index = changes.len();
        changes.push(c);
        legacy_fact_map[legacy_index] = vec![index];
    }

    // Named type and service changes remain independent facts; directional
    // verdicts come only from corresponding use facts. Emitted directly in the
    // exact order `contract::compare(&types(old), &types(new), &OpenApiAdapter)`
    // produces: old services, old schemas, new services, new schemas.
    let new_services: HashSet<&str> = new.services.iter().map(|s| s.name.as_str()).collect();
    for service in &old.services {
        if !new_services.contains(service.name.as_str()) {
            let coordinate = format!("/services/{}", escape(&service.name));
            let mut fact = Change {
                id: String::new(),
                subject: entity_id(Format::Openapi, EntityKind::Service, &coordinate),
                kind: ChangeKind::ServiceRemoved,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(None, &coordinate, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({}).into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            changes.push(fact);
        }
    }

    // Built lazily only when at least one surviving modified Type emits edits.
    struct TypeEditEntry {
        schema_change: Value,
        severity: Severity,
        component_fact_id: Option<String>,
    }
    type TypeEditIndex<'l> = HashMap<(&'l str, &'l str), Vec<TypeEditEntry>>;
    let mut by_type_edit: Option<TypeEditIndex<'_>> = None;

    for name in old.schemas.keys() {
        if !new.schemas.contains_key(name) {
            let coordinate = format!("/types/{}", escape(name));
            let mut fact = Change {
                id: String::new(),
                subject: entity_id(Format::Openapi, EntityKind::Type, &coordinate),
                kind: ChangeKind::TypeRemoved,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(None, &coordinate, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({}).into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            changes.push(fact);
            continue;
        }
        if !resolver.is_component_modified(name) {
            continue;
        }
        let old_val = resolver.old.component_value_rc(name);
        let new_val = resolver.new.component_value_rc(name);
        let docs: (&dyn Targets, &dyn Targets) = (&resolver.old, &resolver.new);
        let (old_aligned, new_aligned) = align_schemas(&old_val, &new_val, docs);
        let mut values = Vec::new();
        let old_declares = |name: &str| resolver.old.declares(name);
        let new_declares = |name: &str| resolver.new.declares(name);
        diff::diff_values(
            &semantic_attributes(&old_aligned, &old_declares),
            &semantic_attributes(&new_aligned, &new_declares),
            &mut String::new(),
            &mut values,
        );
        let mut old_ref_names = Vec::new();
        let mut new_ref_names = Vec::new();
        collect_ref_target_names(&old_val, &mut old_ref_names);
        collect_ref_target_names(&new_val, &mut new_ref_names);
        old_ref_names.sort_unstable();
        new_ref_names.sort_unstable();
        let refs_differ = old_ref_names != new_ref_names;
        if values.is_empty() && !refs_differ {
            continue;
        }
        let coordinate = format!("/types/{}", escape(name));
        let type_id = entity_id(Format::Openapi, EntityKind::Type, &coordinate);
        if !values.is_empty() {
            let index = by_type_edit.get_or_insert_with(|| {
                let mut map: TypeEditIndex<'_> = HashMap::new();
                let mut captured_cursor: HashMap<(&str, &str), usize> = HashMap::new();
                for change in &legacy.changes {
                    let diff::ChangeKind::ComponentSchemaChanged {
                        component,
                        change: edit,
                        ..
                    } = &change.kind
                    else {
                        continue;
                    };
                    // Retargets and aliases do not establish the same named edit.
                    if component.old != component.new
                        || is_schema_keyword_pointer(&edit.pointer, "$ref")
                    {
                        continue;
                    }
                    let key = (component.old.as_str(), edit.pointer.as_str());
                    let cursor = captured_cursor.entry(key).or_insert(0);
                    let component_fact_id = captured_ids
                        .get(&key)
                        .and_then(|slots| slots.get(*cursor).cloned().flatten());
                    *cursor += 1;
                    map.entry(key).or_default().push(TypeEditEntry {
                        schema_change: json!(diff::json::json_schema_change(edit)),
                        severity: verdict(diff::severity(change)),
                        component_fact_id,
                    });
                }
                map
            });
            let old_bools = WrittenBools::new(&old_aligned);
            let new_bools = WrittenBools::new(&new_aligned);
            for value in values {
                let (before, after) = value_change_presence(&value.kind);
                let before = restore_written_bool(before, &old_bools, &value.pointer);
                let after = restore_written_bool(after, &new_bools, &value.pointer);
                let kind = if value.pointer == "/type" {
                    ChangeKind::TypeKindChanged
                } else if is_schema_deprecation_pointer(&value.pointer) {
                    ChangeKind::DeprecatedChanged
                } else {
                    schema_kind(&value, false)
                };
                let schema_position = diff::is_schema_position(&value.pointer);
                let enum_keyword = value
                    .pointer
                    .strip_suffix("/enum")
                    .is_some_and(diff::is_schema_position);
                let matches = |left: &Value, right: &Value, declares: &dyn Fn(&str) -> bool| {
                    left == right
                        || (schema_position
                            && compatible_presence(left, declares)
                                == compatible_presence(right, declares))
                        || as_read_presence(left, &value.pointer, declares) == *right
                        || (enum_keyword
                            && compatible_enum_presence(left) == compatible_enum_presence(right))
                };
                let matched: Vec<&TypeEditEntry> = index
                    .get(&(name.as_str(), value.pointer.as_str()))
                    .into_iter()
                    .flatten()
                    .filter(|entry| {
                        matches(&entry.schema_change["before"], &before, &old_declares)
                            && matches(&entry.schema_change["after"], &after, &new_declares)
                    })
                    .collect();
                let severity = named_type_severity(matched.iter().map(|entry| entry.severity));
                let mut same_edit_as: Vec<String> = matched
                    .iter()
                    .filter_map(|entry| entry.component_fact_id.clone())
                    .collect();
                same_edit_as.sort_unstable();
                same_edit_as.dedup();
                let mut details = json!({
                    "pointer": value.pointer,
                    "before": before,
                    "after": after
                });
                for (key, holds) in diff::json::evidence_entries(value.evidence) {
                    details[key] = holds;
                }
                let mut fact = Change {
                    id: String::new(),
                    subject: type_id.clone(),
                    kind,
                    severity,
                    impacts: vec!["source".into()],
                    native: native(
                        None,
                        &format!("{coordinate}{}", value.pointer),
                        None,
                        None,
                        false,
                    ),
                    native_kind: "surface_changed".into(),
                    details: details.into(),
                    uses: Vec::new(),
                    same_edit_as,
                    extensions: None,
                    accepted: false,
                    accept_reason: None,
                };
                fact.refresh_id();
                changes.push(fact);
            }
        }
        if refs_differ {
            let to_sorted_ids = |names: Vec<String>| -> Vec<String> {
                let mut ids: Vec<String> = names
                    .into_iter()
                    .map(|target| {
                        entity_id(
                            Format::Openapi,
                            EntityKind::Type,
                            &format!("/types/{}", escape(&target)),
                        )
                    })
                    .collect();
                ids.sort();
                ids
            };
            let before_refs = to_sorted_ids(old_ref_names);
            let after_refs = to_sorted_ids(new_ref_names);
            let mut fact = Change {
                id: String::new(),
                subject: type_id,
                kind: ChangeKind::ConstraintChanged,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(None, &coordinate, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({
                    "structural": "references",
                    "before": before_refs,
                    "after": after_refs
                })
                .into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            changes.push(fact);
        }
    }

    let old_services: HashSet<&str> = old.services.iter().map(|s| s.name.as_str()).collect();
    for service in &new.services {
        if !old_services.contains(service.name.as_str()) {
            let coordinate = format!("/services/{}", escape(&service.name));
            let mut fact = Change {
                id: String::new(),
                subject: entity_id(Format::Openapi, EntityKind::Service, &coordinate),
                kind: ChangeKind::ServiceAdded,
                severity: Severity::NonBreaking,
                impacts: vec!["source".into()],
                native: native(None, &coordinate, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({}).into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            changes.push(fact);
        }
    }

    for name in new.schemas.keys() {
        if !old.schemas.contains_key(name) {
            let coordinate = format!("/types/{}", escape(name));
            let mut fact = Change {
                id: String::new(),
                subject: entity_id(Format::Openapi, EntityKind::Type, &coordinate),
                kind: ChangeKind::TypeAdded,
                severity: Severity::NonBreaking,
                impacts: vec!["source".into()],
                native: native(None, &coordinate, None, None, false),
                native_kind: "surface_changed".into(),
                details: json!({}).into(),
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            fact.refresh_id();
            changes.push(fact);
        }
    }

    // Direct supplemental operations pass (replaces `compare(&operations(old),
    // &operations(new), &OpenApiAdapter)`): appends only operation `services`
    // membership changes, inline operation-schema `DeprecatedChanged` facts,
    // and Swagger 2 schema-less parameter defaults & 8 constraints.
    let mut existing_supplemental: Option<HashSet<(String, &'static str, PointerKey)>> = None;
    let mut push_supplemental = |changes: &mut Vec<Change>, candidate: Change| {
        let set = existing_supplemental.get_or_insert_with(|| {
            changes
                .iter()
                .map(|c| (c.subject.clone(), c.kind.as_str(), pointer_key(&c.details)))
                .collect()
        });
        let key = (
            candidate.subject.clone(),
            candidate.kind.as_str(),
            pointer_key(&candidate.details),
        );
        if set.insert(key) {
            changes.push(candidate);
        }
    };

    for old_ep in old_endpoints {
        let Some(&new_ep) =
            new_by_op_key.get(&(old_ep.path.as_str(), method_lower(&old_ep.method)))
        else {
            continue;
        };
        let mut root: Option<String> = None;

        // 1. Operation `services` membership (order-insensitive).
        if old_ep.services != new_ep.services {
            let to_sorted_service_ids = |services: &[String]| -> Vec<String> {
                let mut ids: Vec<String> = services
                    .iter()
                    .map(|s| {
                        entity_id(
                            Format::Openapi,
                            EntityKind::Service,
                            &format!("/services/{}", escape(s)),
                        )
                    })
                    .collect();
                ids.sort();
                ids
            };
            let old_svc_ids = to_sorted_service_ids(&old_ep.services);
            let new_svc_ids = to_sorted_service_ids(&new_ep.services);
            if old_svc_ids != new_svc_ids {
                let op_root = root.get_or_insert_with(|| operation_coordinate(old_ep));
                let mut fact = Change {
                    id: String::new(),
                    subject: entity_id(Format::Openapi, EntityKind::Operation, op_root),
                    kind: ChangeKind::ConstraintChanged,
                    severity: Severity::Review,
                    impacts: vec!["source".into()],
                    native: native(Some(old_ep), "", None, None, false),
                    native_kind: "surface_changed".into(),
                    details: json!({
                        "structural": "services",
                        "before": old_svc_ids,
                        "after": new_svc_ids
                    })
                    .into(),
                    uses: Vec::new(),
                    same_edit_as: Vec::new(),
                    extensions: None,
                    accepted: false,
                    accept_reason: None,
                };
                fact.refresh_id();
                push_supplemental(&mut changes, fact);
            }
        }

        // 2. Paired parameters: inline `DeprecatedChanged` + Swagger 2 defaults & constraints.
        let new_param_map: Option<HashMap<(&str, &str), &crate::models::Parameter>> =
            (new_ep.parameters.len() > 8).then(|| {
                let mut map = HashMap::with_capacity(new_ep.parameters.len());
                for p in &new_ep.parameters {
                    map.entry((p.parameter_in.as_str(), p.name.as_str()))
                        .or_insert(p);
                }
                map
            });
        let old_first_body = first_body_name(old_ep);
        let new_first_body = first_body_name(new_ep);

        for old_p in &old_ep.parameters {
            let Some(new_p) = (match &new_param_map {
                Some(map) => map
                    .get(&(old_p.parameter_in.as_str(), old_p.name.as_str()))
                    .copied(),
                None => new_ep
                    .parameters
                    .iter()
                    .find(|p| p.parameter_in == old_p.parameter_in && p.name == old_p.name),
            }) else {
                continue;
            };
            let is_allowed_body = old_p.parameter_in != "body"
                || old_p.media_type.is_some()
                || new_p.media_type.is_some()
                || Some(old_p.name.as_str()) == old_first_body
                || Some(new_p.name.as_str()) == new_first_body;
            let is_swagger = old_p.schema.is_none() || new_p.schema.is_none();

            if !is_swagger {
                if !is_allowed_body {
                    continue;
                }
                let (Some(old_s), Some(new_s)) = (&old_p.schema, &new_p.schema) else {
                    unreachable!();
                };
                if schemas_identical(old_s, new_s)
                    || (!schema_has_deprecated_key(old_s) && !schema_has_deprecated_key(new_s))
                {
                    continue;
                }
                let (old_val, new_val) = (schema_value(old_s), schema_value(new_s));
                let mut values = Vec::new();
                let mut path = String::from("/schema");
                let docs: (&dyn Targets, &dyn Targets) = (&resolver.old, &resolver.new);
                let (old_val, new_val) = align_schemas(&old_val, &new_val, docs);
                // Only `deprecated` is read (`use_deprecations`).
                diff::diff_opaque_values(
                    &semantic_attributes(&old_val, &|_| false),
                    &semantic_attributes(&new_val, &|_| false),
                    &mut path,
                    &mut values,
                );
                let mut arg_id: Option<String> = None;
                for value in values {
                    if !is_schema_deprecation_pointer(&value.pointer) {
                        continue;
                    }
                    let stripped = value
                        .pointer
                        .strip_prefix("/schema")
                        .unwrap_or(&value.pointer);
                    let (before, after) = value_change_presence(&value.kind);
                    let subject = arg_id
                        .get_or_insert_with(|| {
                            let op_root = root.get_or_insert_with(|| operation_coordinate(old_ep));
                            entity_id(
                                Format::Openapi,
                                EntityKind::Argument,
                                &format!(
                                    "{op_root}/arguments/{}/{}",
                                    escape(&old_p.parameter_in),
                                    escape(&old_p.name)
                                ),
                            )
                        })
                        .clone();
                    let mut fact = Change {
                        id: String::new(),
                        subject,
                        kind: ChangeKind::DeprecatedChanged,
                        severity: Severity::Review,
                        impacts: vec!["source".into()],
                        native: native(
                            Some(old_ep),
                            stripped,
                            Some(old_p.parameter_in.clone()),
                            None,
                            false,
                        ),
                        native_kind: "surface_changed".into(),
                        details: json!({
                            "pointer": stripped,
                            "before": before,
                            "after": after
                        })
                        .into(),
                        uses: Vec::new(),
                        same_edit_as: Vec::new(),
                        extensions: None,
                        accepted: false,
                        accept_reason: None,
                    };
                    fact.refresh_id();
                    push_supplemental(&mut changes, fact);
                }
            } else {
                if old_p.schema.is_none()
                    && new_p.schema.is_none()
                    && old_p.extensions == new_p.extensions
                {
                    continue;
                }
                let old_val = old_p
                    .schema
                    .as_ref()
                    .map(schema_value)
                    .unwrap_or_else(|| extensions_value(&old_p.extensions));
                let new_val = new_p
                    .schema
                    .as_ref()
                    .map(schema_value)
                    .unwrap_or_else(|| extensions_value(&new_p.extensions));
                let mut values = Vec::new();
                let mut path = String::from("/schema");
                let docs: (&dyn Targets, &dyn Targets) = (&resolver.old, &resolver.new);
                let (old_val, new_val) = align_schemas(&old_val, &new_val, docs);
                // Only `deprecated` is read (`use_deprecations`).
                diff::diff_opaque_values(
                    &semantic_attributes(&old_val, &|_| false),
                    &semantic_attributes(&new_val, &|_| false),
                    &mut path,
                    &mut values,
                );
                let mut arg_id: Option<String> = None;
                for value in values {
                    let is_dep = is_schema_deprecation_pointer(&value.pointer);
                    let kind = if is_dep {
                        if !is_allowed_body {
                            continue;
                        }
                        ChangeKind::DeprecatedChanged
                    } else {
                        let k = schema_kind(&value, true);
                        let keep = k == ChangeKind::DefaultChanged
                            || (k == ChangeKind::ConstraintChanged
                                && SWAGGER_CONSTRAINT_SUFFIXES
                                    .iter()
                                    .any(|suffix| value.pointer.ends_with(suffix)));
                        if !keep {
                            continue;
                        }
                        k
                    };
                    let stripped = value
                        .pointer
                        .strip_prefix("/schema")
                        .unwrap_or(&value.pointer);
                    // `DeprecatedChanged` is promoted to the use root so both
                    // `native.pointer` and `details.pointer` drop `/schema`;
                    // Swagger 2 default/constraint facts retain `/schema/...` in
                    // `details.pointer` while `native.pointer` drops `/schema`.
                    let detail_pointer = if is_dep { stripped } else { &value.pointer };
                    let (before, after) = value_change_presence(&value.kind);
                    let subject = arg_id
                        .get_or_insert_with(|| {
                            let op_root = root.get_or_insert_with(|| operation_coordinate(old_ep));
                            entity_id(
                                Format::Openapi,
                                EntityKind::Argument,
                                &format!(
                                    "{op_root}/arguments/{}/{}",
                                    escape(&old_p.parameter_in),
                                    escape(&old_p.name)
                                ),
                            )
                        })
                        .clone();
                    let mut fact = Change {
                        id: String::new(),
                        subject,
                        kind,
                        severity: Severity::Review,
                        impacts: vec!["source".into()],
                        native: native(
                            Some(old_ep),
                            stripped,
                            Some(old_p.parameter_in.clone()),
                            None,
                            false,
                        ),
                        native_kind: "surface_changed".into(),
                        details: json!({
                            "pointer": detail_pointer,
                            "before": before,
                            "after": after
                        })
                        .into(),
                        uses: Vec::new(),
                        same_edit_as: Vec::new(),
                        extensions: None,
                        accepted: false,
                        accept_reason: None,
                    };
                    fact.refresh_id();
                    push_supplemental(&mut changes, fact);
                }
            }
        }

        // 3. Paired responses: inline `DeprecatedChanged`.
        for (status, old_resp) in &old_ep.responses {
            let Some(new_resp) = new_ep.responses.get(status) else {
                continue;
            };
            let (Some(old_s), Some(new_s)) = (
                crate::markdown::response_schema(old_resp),
                crate::markdown::response_schema(new_resp),
            ) else {
                continue;
            };
            if schemas_identical(old_s, new_s)
                || (!schema_has_deprecated_key(old_s) && !schema_has_deprecated_key(new_s))
            {
                continue;
            }
            let (old_val, new_val) = (schema_value(old_s), schema_value(new_s));
            let docs: (&dyn Targets, &dyn Targets) = (&resolver.old, &resolver.new);
            let (old_val, new_val) = align_schemas(&old_val, &new_val, docs);
            let mut values = Vec::new();
            // Only `deprecated` is read (`use_deprecations`).
            diff::diff_values(
                &semantic_attributes(&old_val, &|_| false),
                &semantic_attributes(&new_val, &|_| false),
                &mut String::new(),
                &mut values,
            );
            let mut result_id: Option<String> = None;
            for value in values {
                if !is_schema_deprecation_pointer(&value.pointer) {
                    continue;
                }
                let (before, after) = value_change_presence(&value.kind);
                let subject = result_id
                    .get_or_insert_with(|| {
                        let op_root = root.get_or_insert_with(|| operation_coordinate(old_ep));
                        entity_id(
                            Format::Openapi,
                            EntityKind::Result,
                            &format!("{op_root}/results/{}", escape(status)),
                        )
                    })
                    .clone();
                let mut fact = Change {
                    id: String::new(),
                    subject,
                    kind: ChangeKind::DeprecatedChanged,
                    severity: Severity::Review,
                    impacts: vec!["source".into()],
                    native: native(
                        Some(old_ep),
                        &value.pointer,
                        None,
                        Some(status.clone()),
                        false,
                    ),
                    native_kind: "surface_changed".into(),
                    details: json!({
                        "pointer": value.pointer,
                        "before": before,
                        "after": after
                    })
                    .into(),
                    uses: Vec::new(),
                    same_edit_as: Vec::new(),
                    extensions: None,
                    accepted: false,
                    accept_reason: None,
                };
                fact.refresh_id();
                push_supplemental(&mut changes, fact);
            }
        }
    }

    // The legacy schema differ strips `deprecated`, so also compare each
    // ref-bearing operation use for deprecation changes. References stay
    // edges (#181): a deprecation inside a shared component is the type's own
    // fact, reported once; this pass finds those beside a `$ref` or where a
    // use switched between inline and referenced form. The subject and
    // native coordinate remain use-site specific. A reference retargeted to a
    // differently named component is no type's own change, so the edges each
    // use reaches are collected for `component_deprecation_facts`.
    let mut use_edges: Vec<(RefEdge, String)> = Vec::new();
    let mut deprecations = DeprecationMemo::new();
    let mut seen = DeprecationsSeen::new(&changes);
    for before in old_endpoints {
        let Some(&after) = new_by_key.get(&(before.method.as_str(), before.path.as_str())) else {
            continue;
        };
        let mut root: Option<String> = None;
        let before_first_body = first_body_name(before);
        let after_first_body = first_body_name(after);
        let after_param_map: Option<HashMap<(&str, &str), &crate::models::Parameter>> =
            (after.parameters.len() > 8).then(|| {
                let mut map = HashMap::with_capacity(after.parameters.len());
                for p in &after.parameters {
                    map.entry((p.name.as_str(), p.parameter_in.as_str()))
                        .or_insert(p);
                }
                map
            });
        for parameter in &before.parameters {
            if parameter.parameter_in == "body"
                && before_first_body != Some(parameter.name.as_str())
            {
                continue;
            }
            // Bodies compared media type by media type (#154): every media
            // type both sides declare, inline or not, since the surface
            // compares a body argument only when its name (which carries the
            // media type once there are several) is the same on both sides.
            if parameter.parameter_in == "body"
                && let Some(pairs) = diff::media_body_pairs(before, after)
            {
                let is_moved_dest =
                    moved_destinations.contains(&(before.method.as_str(), before.path.as_str()));
                for (media_type, left_param, right_param) in pairs {
                    if let (Some(left_s), Some(right_s)) = (&left_param.schema, &right_param.schema)
                        && resolver.schemas_equal(left_s, right_s)
                    {
                        continue;
                    }
                    let subject = body_argument_id(before, &left_param.name);
                    if !is_moved_dest
                        || after
                            .parameters
                            .iter()
                            .any(|p| p.parameter_in == "body" && p.name == left_param.name)
                    {
                        use_ops.entry(subject.clone()).or_insert_with(|| {
                            (
                                before.path.clone(),
                                method_lower(&before.method).into_owned(),
                            )
                        });
                    }
                    let left_val = left_param
                        .schema
                        .as_ref()
                        .map(schema_json)
                        .unwrap_or_else(|| extensions_value(&left_param.extensions));
                    let right_val = right_param
                        .schema
                        .as_ref()
                        .map(schema_json)
                        .unwrap_or_else(|| extensions_value(&right_param.extensions));
                    use_deprecations(
                        &mut changes,
                        &mut seen,
                        &mut use_edges,
                        &mut deprecations,
                        resolver,
                        before,
                        &subject,
                        &left_val,
                        &right_val,
                        (Some("body".into()), None),
                        Some(media_type),
                    );
                }
                continue;
            }
            let Some(next) = (match &after_param_map {
                Some(map) => map
                    .get(&(parameter.name.as_str(), parameter.parameter_in.as_str()))
                    .copied(),
                None => after
                    .parameters
                    .iter()
                    .find(|p| p.name == parameter.name && p.parameter_in == parameter.parameter_in),
            }) else {
                continue;
            };
            if next.parameter_in == "body" && after_first_body != Some(next.name.as_str()) {
                continue;
            }
            // Only ref-bearing schemas can hide a deprecation change the
            // legacy differ strips; provably identical ones have none. Check
            // directly on `&Schema` before allocating JSON values.
            if !(parameter.schema.as_ref().is_some_and(schema_contains_ref)
                || next.schema.as_ref().is_some_and(schema_contains_ref))
            {
                continue;
            }
            if let (Some(left_s), Some(right_s)) = (&parameter.schema, &next.schema)
                && resolver.schemas_equal(left_s, right_s)
            {
                continue;
            }
            let left_val = parameter
                .schema
                .as_ref()
                .map(schema_json)
                .unwrap_or_else(|| extensions_value(&parameter.extensions));
            let right_val = next
                .schema
                .as_ref()
                .map(schema_json)
                .unwrap_or_else(|| extensions_value(&next.extensions));
            let compared = deprecation_values(&mut deprecations, resolver, &left_val, &right_val);
            let op_root = root.get_or_insert_with(|| operation_coordinate(before));
            let subject = entity_id(
                Format::Openapi,
                EntityKind::Argument,
                &format!(
                    "{op_root}/arguments/{}/{}",
                    escape(&parameter.parameter_in),
                    escape(&parameter.name)
                ),
            );
            let (values, edges, _) = &*compared;
            if !edges.is_empty() {
                use_ops.entry(subject.clone()).or_insert_with(|| {
                    (
                        before.path.clone(),
                        method_lower(&before.method).into_owned(),
                    )
                });
                use_edges.extend(edges.iter().map(|edge| (edge.clone(), subject.clone())));
            }
            append_deprecation_facts(
                &mut changes,
                &mut seen,
                &subject,
                before,
                values,
                Some(parameter.parameter_in.clone()),
                None,
                None,
            );
        }
        for (status, response) in &before.responses {
            let Some(next) = after.responses.get(status) else {
                continue;
            };
            // Responses compared media type by media type (#154): the
            // surface's result holds only the first schema, so every media
            // type both sides declare is compared here, inline or not.
            if let Some(pairs) = diff::media_response_pairs(response, next) {
                let mut subject: Option<String> = None;
                for (media_type, left, right) in pairs {
                    let (Some(left), Some(right)) = (left, right) else {
                        continue;
                    };
                    if resolver.schemas_equal(left, right) {
                        continue;
                    }
                    let subject = subject.get_or_insert_with(|| {
                        let op_root = root.get_or_insert_with(|| operation_coordinate(before));
                        let id = entity_id(
                            Format::Openapi,
                            EntityKind::Result,
                            &format!("{op_root}/results/{}", escape(status)),
                        );
                        use_ops.entry(id.clone()).or_insert_with(|| {
                            (
                                before.path.clone(),
                                method_lower(&before.method).into_owned(),
                            )
                        });
                        id
                    });
                    let (left_val, right_val) = (schema_json(left), schema_json(right));
                    use_deprecations(
                        &mut changes,
                        &mut seen,
                        &mut use_edges,
                        &mut deprecations,
                        resolver,
                        before,
                        subject,
                        &left_val,
                        &right_val,
                        (None, Some(status.clone())),
                        Some(media_type),
                    );
                }
                continue;
            }
            let (Some(left), Some(right)) = (
                crate::markdown::response_schema(response),
                crate::markdown::response_schema(next),
            ) else {
                continue;
            };
            if !(schema_contains_ref(left) || schema_contains_ref(right))
                || resolver.schemas_equal(left, right)
            {
                continue;
            }
            let (left_val, right_val) = (schema_json(left), schema_json(right));
            let compared = deprecation_values(&mut deprecations, resolver, &left_val, &right_val);
            let op_root = root.get_or_insert_with(|| operation_coordinate(before));
            let subject = entity_id(
                Format::Openapi,
                EntityKind::Result,
                &format!("{op_root}/results/{}", escape(status)),
            );
            let (values, edges, _) = &*compared;
            if !edges.is_empty() {
                use_ops.entry(subject.clone()).or_insert_with(|| {
                    (
                        before.path.clone(),
                        method_lower(&before.method).into_owned(),
                    )
                });
                use_edges.extend(edges.iter().map(|edge| (edge.clone(), subject.clone())));
            }
            append_deprecation_facts(
                &mut changes,
                &mut seen,
                &subject,
                before,
                values,
                None,
                Some(status.clone()),
                None,
            );
        }
    }
    component_deprecation_facts(&mut changes, resolver, use_edges);

    for e in old_endpoints {
        if let Some(&next) = new_by_key.get(&(e.method.as_str(), e.path.as_str())) {
            let old_has_ctrl = e.parameters.iter().any(|p| {
                p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str())
            });
            let new_has_ctrl = next.parameters.iter().any(|p| {
                p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str())
            });
            if !old_has_ctrl && !new_has_ctrl {
                continue;
            }
            if old_has_ctrl && new_has_ctrl && pagination_inputs_equal(e, next, resolver) {
                continue;
            }
            let before = pagination(e, &resolver.old);
            let after = pagination(next, &resolver.new);
            if before != after && (before.is_some() || after.is_some()) {
                let mut c = Change {
                    id: String::new(),
                    subject: entity_id(
                        Format::Openapi,
                        EntityKind::Operation,
                        &operation_coordinate(e),
                    ),
                    kind: ChangeKind::PaginationChanged,
                    severity: Severity::Review,
                    impacts: vec!["source".into()],
                    native: native(Some(e), "", None, None, true),
                    native_kind: "pagination_inferred".into(),
                    details: {
                        // The side that now holds evidence describes it; for a
                        // removal, the old evidence does.
                        let (confidence, rule) = pagination_strength(
                            after.as_ref().or(before.as_ref()).expect("one side"),
                        );
                        json!({"before":before,"after":after,"confidence":confidence,"evidence_rule":rule})
                        .into()
                    },
                    uses: Vec::new(),
                    same_edit_as: Vec::new(),
                    extensions: None,
                    accepted: false,
                    accept_reason: None,
                };
                c.refresh_id();
                changes.push(c);
            }
        }
    }
    resolve_skipped_deprecation_rows(&legacy.changes, &mut legacy_fact_map, &changes);
    Ok((changes, use_ops, legacy_fact_map))
}

/// Resolves legacy rows skipped by `is_schema_deprecation_pointer` to the v2
/// `DeprecatedChanged` facts emitted for the same edit. A skipped row with no
/// matching fact keeps an empty list, which the legacy gate treats as
/// non-gating (no `vc2_` ID exists that could clear it).
fn resolve_skipped_deprecation_rows(
    legacy_changes: &[diff::Change],
    legacy_fact_map: &mut LegacyFactMap,
    changes: &[Change],
) {
    enum RowScope<'a> {
        Operation {
            method: &'a str,
            path: &'a str,
            parameter_in: Option<&'a str>,
            status: Option<&'a str>,
            media_type: Option<&'a str>,
        },
        Component {
            type_ids: [String; 2],
            names: (&'a str, &'a str),
            use_ids: Vec<String>,
        },
    }

    fn use_ids(uses: &[diff::SchemaUse]) -> Vec<String> {
        let mut ids = Vec::new();
        for use_ in uses {
            let root = operation_root(&use_.endpoint.path, &use_.endpoint.method);
            let id = match &use_.location {
                diff::UseLocation::Parameter { name, location } => entity_id(
                    Format::Openapi,
                    EntityKind::Argument,
                    &format!("{root}/arguments/{}/{}", escape(location), escape(name)),
                ),
                diff::UseLocation::RequestBody { name, .. } => entity_id(
                    Format::Openapi,
                    EntityKind::Argument,
                    &format!("{root}/arguments/body/{}", escape(name)),
                ),
                diff::UseLocation::Response { status, .. } => entity_id(
                    Format::Openapi,
                    EntityKind::Result,
                    &format!("{root}/results/{}", escape(status)),
                ),
            };
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    fn normalize_pointer(pointer: &str) -> &str {
        pointer.strip_prefix("/schema").unwrap_or(pointer)
    }

    for (index, row) in legacy_changes.iter().enumerate() {
        if !legacy_fact_map[index].is_empty() {
            continue;
        }
        use diff::ChangeKind as K;
        let (pointer, scope): (&str, RowScope<'_>) = match &row.kind {
            K::ComponentSchemaChanged {
                component,
                change,
                uses,
                ..
            } if is_schema_deprecation_pointer(&change.pointer) => (
                &change.pointer,
                RowScope::Component {
                    type_ids: [
                        entity_id(
                            Format::Openapi,
                            EntityKind::Type,
                            &format!("/types/{}", escape(&component.old)),
                        ),
                        entity_id(
                            Format::Openapi,
                            EntityKind::Type,
                            &format!("/types/{}", escape(&component.new)),
                        ),
                    ],
                    names: (&component.old, &component.new),
                    use_ids: use_ids(uses),
                },
            ),
            K::ParameterSchemaChanged {
                location, change, ..
            } if is_schema_deprecation_pointer(&change.pointer) => (
                &change.pointer,
                RowScope::Operation {
                    method: &row.endpoint.method,
                    path: &row.endpoint.path,
                    parameter_in: Some(location),
                    status: None,
                    media_type: None,
                },
            ),
            K::RequestSchemaChanged {
                media_type, change, ..
            } if is_schema_deprecation_pointer(&change.pointer) => (
                &change.pointer,
                RowScope::Operation {
                    method: &row.endpoint.method,
                    path: &row.endpoint.path,
                    parameter_in: Some("body"),
                    status: None,
                    media_type: media_type.as_deref(),
                },
            ),
            K::ResponseSchemaChanged {
                status,
                media_type,
                change,
                ..
            } if is_schema_deprecation_pointer(&change.pointer) => (
                &change.pointer,
                RowScope::Operation {
                    method: &row.endpoint.method,
                    path: &row.endpoint.path,
                    parameter_in: None,
                    status: Some(status),
                    media_type: media_type.as_deref(),
                },
            ),
            _ => continue,
        };
        let change = match &row.kind {
            K::ComponentSchemaChanged { change, .. }
            | K::ParameterSchemaChanged { change, .. }
            | K::RequestSchemaChanged { change, .. }
            | K::ResponseSchemaChanged { change, .. } => change,
            _ => unreachable!("matched skipped deprecation row"),
        };
        let (before, after) = value_change_presence(&change.kind);
        let before = diff::json::canonical_json(&before);
        let after = diff::json::canonical_json(&after);
        let mut matched = Vec::new();
        for (candidate_index, candidate) in changes.iter().enumerate() {
            if candidate.kind != ChangeKind::DeprecatedChanged {
                continue;
            }
            let Some(candidate_pointer) = candidate.details.get("pointer").and_then(Value::as_str)
            else {
                continue;
            };
            if normalize_pointer(candidate_pointer) != normalize_pointer(pointer) {
                continue;
            }
            let (Some(candidate_before), Some(candidate_after)) = (
                candidate.details.get("before"),
                candidate.details.get("after"),
            ) else {
                continue;
            };
            if diff::json::canonical_json(candidate_before) != before
                || diff::json::canonical_json(candidate_after) != after
            {
                continue;
            }
            let in_scope = match &scope {
                RowScope::Operation {
                    method,
                    path,
                    parameter_in,
                    status,
                    media_type,
                } => match &candidate.native {
                    NativeLocation::Openapi {
                        method: Some(candidate_method),
                        path: Some(candidate_path),
                        parameter_in: candidate_parameter_in,
                        status: candidate_status,
                        ..
                    } => {
                        candidate_method == method
                            && candidate_path == path
                            && parameter_in.is_none_or(|expected| {
                                candidate_parameter_in.as_deref() == Some(expected)
                            })
                            && status.is_none_or(|expected| {
                                candidate_status.as_deref() == Some(expected)
                            })
                            && media_type.is_none_or(|expected| {
                                candidate.details.get("media_type").and_then(Value::as_str)
                                    == Some(expected)
                            })
                    }
                    _ => false,
                },
                RowScope::Component {
                    type_ids,
                    names,
                    use_ids,
                } => {
                    type_ids.contains(&candidate.subject)
                        || use_ids.contains(&candidate.subject)
                        || candidate
                            .details
                            .get("component")
                            .and_then(Value::as_str)
                            .is_some_and(|component| component == names.0 || component == names.1)
                }
            };
            if in_scope {
                matched.push(candidate_index);
            }
        }
        matched.sort_unstable();
        matched.dedup();
        legacy_fact_map[index] = matched;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{Change as LegacyChange, ChangeKind as LegacyKind};
    use crate::models::OperationSurface;
    use crate::report::EndpointRef;

    #[test]
    fn skipped_deprecation_row_without_v2_fact_maps_empty() {
        let legacy = vec![LegacyChange {
            endpoint: EndpointRef {
                method: "GET".into(),
                path: "/items".into(),
                surface: OperationSurface::Path,
            },
            kind: LegacyKind::ParameterSchemaChanged {
                name: "q".into(),
                location: "query".into(),
                change: ValueChange::new(
                    "/properties/a/deprecated",
                    ValueChangeKind::Changed {
                        old: json!(false),
                        new: json!(true),
                    },
                ),
                fail_closed: None,
            },
        }];
        let mut map: LegacyFactMap = vec![Vec::new()];
        resolve_skipped_deprecation_rows(&legacy, &mut map, &[]);
        assert_eq!(map, vec![Vec::<usize>::new()]);
    }
}
