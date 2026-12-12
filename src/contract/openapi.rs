//! OpenAPI adapter. Legacy endpoint diff rules are retained; independent named
//! type facts inherit matching directional use verdicts when available.
use super::*;
use crate::diff::{self, Location, ValueChange, ValueChangeKind};
use crate::models::AdditionalProperties;
use crate::resolve::{
    DocResolver, PairResolver, RefEdge, schema_contains_ref, schema_json, schemas_identical,
};
use crate::{ApiDocumentation, Endpoint, Schema};
use serde_json::json;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Conservative compatibility policy for context-free surface comparisons.
pub struct OpenApiAdapter;
impl Adapter for OpenApiAdapter {
    fn normalize_attributes(&self, subject: &Entity) -> Value {
        let mut value = semantic_attributes(&subject.attributes);
        if subject.kind == EntityKind::Operation
            && let Some(map) = value.as_object_mut()
        {
            map.remove("summary");
        }
        value
    }
    fn change_location(&self, subject: &Entity, suffix: &str) -> NativeLocation {
        let mut native = subject.native.clone();
        if let NativeLocation::Openapi { pointer, .. } = &mut native {
            pointer.push_str(if subject.kind == EntityKind::Argument {
                suffix.strip_prefix("/schema").unwrap_or(suffix)
            } else {
                suffix
            });
        }
        native
    }

    fn attribute_kind(
        &self,
        subject: &Entity,
        pointer: &str,
        kind: &ValueChangeKind,
    ) -> ChangeKind {
        if subject.kind == EntityKind::Type && pointer == "/type" {
            ChangeKind::TypeKindChanged
        } else if is_schema_deprecation_pointer(pointer) {
            ChangeKind::DeprecatedChanged
        } else {
            schema_kind(
                &ValueChange {
                    pointer: pointer.into(),
                    kind: kind.clone(),
                },
                subject.kind == EntityKind::Argument,
            )
        }
    }

    fn structural_kind(&self, subject: &Entity, field: &str) -> Option<ChangeKind> {
        match field {
            "native" => Some(ChangeKind::WireIdentityChanged),
            "references" => Some(ChangeKind::ConstraintChanged),
            "services" | "parent" | "name" => Some(ChangeKind::ConstraintChanged),
            _ if subject.kind == EntityKind::Operation => None,
            _ => Some(ChangeKind::ConstraintChanged),
        }
    }

    fn classify(&self, subject: &Entity, kind: ChangeKind, _: &Value) -> (Severity, Vec<String>) {
        let severity = match kind {
            ChangeKind::OperationRemoved | ChangeKind::OperationMoved => Severity::Breaking,
            ChangeKind::OperationAdded | ChangeKind::TypeAdded | ChangeKind::ServiceAdded => {
                Severity::NonBreaking
            }
            ChangeKind::ArgumentAdded if subject.attributes["required"] == true => {
                Severity::Breaking
            }
            _ => Severity::Review,
        };
        (severity, vec!["source".into()])
    }
}

fn escape(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}
fn operation_coordinate(e: &Endpoint) -> String {
    format!("/paths/{}/{}", escape(&e.path), e.method.to_lowercase())
}
fn native(
    e: Option<&Endpoint>,
    pointer: &str,
    parameter_in: Option<String>,
    status: Option<String>,
    resolved: bool,
) -> NativeLocation {
    NativeLocation::Openapi {
        method: e.map(|e| e.method.clone()),
        path: e.map(|e| e.path.clone()),
        parameter_in,
        status,
        pointer: pointer.into(),
        resolved,
    }
}
fn node(
    kind: EntityKind,
    name: &str,
    coordinate: &str,
    parent: Option<String>,
    native: NativeLocation,
    attributes: Value,
) -> Entity {
    Entity {
        id: entity_id(Format::Openapi, kind, coordinate),
        kind,
        name: name.into(),
        parent,
        services: vec![],
        native,
        attributes,
        references: vec![],
        extensions: indexmap::IndexMap::new(),
    }
}
fn schema_value(schema: &Schema) -> Value {
    serde_json::to_value(schema).expect("schema serializes")
}
fn refs(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(name) = reference
                    .strip_prefix("#/components/schemas/")
                    .or_else(|| reference.strip_prefix("#/definitions/"))
            {
                let id = entity_id(
                    Format::Openapi,
                    EntityKind::Type,
                    &format!(
                        "/types/{}",
                        escape(&crate::utils::decode_json_pointer_token(name))
                    ),
                );
                if !out.contains(&id) {
                    out.push(id);
                }
            }
            for value in map.values() {
                refs(value, out);
            }
        }
        Value::Array(values) => {
            for value in values {
                refs(value, out);
            }
        }
        _ => {}
    }
}
fn schema_nodes(
    entities: &mut Vec<Entity>,
    value: &Value,
    root: &str,
    parent: &str,
    e: Option<&Endpoint>,
    pointer: &str,
) {
    if let Some(properties) = value.get("properties").and_then(Value::as_object) {
        for (name, schema) in properties {
            let p = format!("{pointer}/properties/{}", escape(name));
            let coordinate = format!("{root}{p}");
            let mut field = node(
                EntityKind::Field,
                name,
                &coordinate,
                Some(parent.into()),
                native(e, &p, None, None, false),
                schema.clone(),
            );
            let required = value
                .get("required")
                .and_then(Value::as_array)
                .is_some_and(|items| items.iter().any(|v| v == name));
            if let Some(attributes) = field.attributes.as_object_mut() {
                attributes.insert("x-vimanam-required".into(), json!(required));
            }
            refs(schema, &mut field.references);
            let id = field.id.clone();
            entities.push(field);
            schema_nodes(entities, schema, root, &id, e, &p);
        }
    }
    if let Some(values) = value.get("enum").and_then(Value::as_array) {
        for value in values {
            let name = canonical_json(value);
            let coordinate = format!("{root}{pointer}/enum/{name}");
            entities.push(node(
                EntityKind::Value,
                &name,
                &coordinate,
                Some(parent.into()),
                native(e, pointer, None, None, false),
                json!({"value":value}),
            ));
        }
    }
    if let Some(items) = value.get("items") {
        schema_nodes(
            entities,
            items,
            root,
            parent,
            e,
            &format!("{pointer}/items"),
        );
    }
    for key in ["allOf", "oneOf", "anyOf"] {
        if let Some(items) = value.get(key).and_then(Value::as_array) {
            for (i, item) in items.iter().enumerate() {
                schema_nodes(
                    entities,
                    item,
                    root,
                    parent,
                    e,
                    &format!("{pointer}/{key}/{i}"),
                );
            }
        }
    }
    if let Some(additional) = value.get("additionalProperties").filter(|v| v.is_object()) {
        schema_nodes(
            entities,
            additional,
            root,
            parent,
            e,
            &format!("{pointer}/additionalProperties"),
        );
    }
}

/// Adapt the existing parsed OpenAPI IR into a neutral surface. Refs remain
/// edges; named schemas are not expanded into operation-local copies.
pub fn adapt(api: &ApiDocumentation) -> Contract {
    adapt_with_extensions(api, &[])
}

/// [`adapt`] with opt-in `x-*` vendor-extension metadata attached to operation
/// [`Entity`] records (`diff --include-extensions`). Selected extensions are
/// excluded from [`entity_id`] and surface attribute comparison.
pub fn adapt_with_extensions(api: &ApiDocumentation, include_extensions: &[String]) -> Contract {
    let mut entities = vec![];
    for service in &api.services {
        let coordinate = format!("/services/{}", escape(&service.name));
        entities.push(node(
            EntityKind::Service,
            &service.name,
            &coordinate,
            None,
            native(None, &coordinate, None, None, false),
            json!({"description":service.description}),
        ));
    }
    for e in &api.endpoints {
        let coordinate = operation_coordinate(e);
        let mut operation = node(
            EntityKind::Operation,
            e.operation_id.as_deref().unwrap_or(&e.path),
            &coordinate,
            None,
            native(Some(e), "", None, None, false),
            json!({"operation_id":e.operation_id,"summary":e.summary,"description":e.description,"deprecated":e.deprecated}),
        );
        operation.extensions = select_extensions(e, include_extensions);
        operation.services = e
            .services
            .iter()
            .map(|s| {
                entity_id(
                    Format::Openapi,
                    EntityKind::Service,
                    &format!("/services/{}", escape(s)),
                )
            })
            .collect();
        let parent = operation.id.clone();
        entities.push(operation);
        for p in &e.parameters {
            let path = format!(
                "{coordinate}/arguments/{}/{}",
                escape(&p.parameter_in),
                escape(&p.name)
            );
            let value = p
                .schema
                .as_ref()
                .map(schema_value)
                .unwrap_or_else(|| extensions_value(&p.extensions));
            let mut argument = node(
                EntityKind::Argument,
                &p.name,
                &path,
                Some(parent.clone()),
                native(Some(e), "", Some(p.parameter_in.clone()), None, false),
                json!({"required":p.required.unwrap_or(false),"description":p.description,"schema":value}),
            );
            refs(&value, &mut argument.references);
            let id = argument.id.clone();
            entities.push(argument);
            schema_nodes(&mut entities, &value, &path, &id, Some(e), "");
        }
        for (status, response) in &e.responses {
            let path = format!("{coordinate}/results/{}", escape(status));
            let value = crate::markdown::response_schema(response)
                .map(schema_value)
                .unwrap_or(Value::Null);
            let mut result = node(
                EntityKind::Result,
                status,
                &path,
                Some(parent.clone()),
                native(Some(e), "", None, Some(status.clone()), false),
                value.clone(),
            );
            refs(&value, &mut result.references);
            let id = result.id.clone();
            entities.push(result);
            schema_nodes(&mut entities, &value, &path, &id, Some(e), "");
        }
    }
    for (name, schema) in &api.schemas {
        let coordinate = format!("/types/{}", escape(name));
        let value = schema_value(schema);
        let mut ty = node(
            EntityKind::Type,
            name,
            &coordinate,
            None,
            native(None, &coordinate, None, None, false),
            value.clone(),
        );
        refs(&value, &mut ty.references);
        let id = ty.id.clone();
        entities.push(ty);
        schema_nodes(&mut entities, &value, &coordinate, &id, None, "");
    }
    Contract {
        format: Format::Openapi,
        title: api.title.clone(),
        version: api.version.clone(),
        entities,
    }
}

/// Parse an OpenAPI file and return its neutral surface.
pub fn parse(path: impl AsRef<std::path::Path>) -> anyhow::Result<Contract> {
    Ok(adapt(&crate::parse_openapi(path)?))
}

/// Parse OpenAPI bytes and return its neutral surface.
pub fn parse_bytes(bytes: &[u8], extension: &str) -> anyhow::Result<Contract> {
    Ok(adapt(&crate::parse_openapi_bytes(bytes, extension, None)?))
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
fn verdict(s: diff::Severity) -> Severity {
    match s {
        diff::Severity::Breaking => Severity::Breaking,
        diff::Severity::NonBreaking => Severity::NonBreaking,
        diff::Severity::Review => Severity::Review,
    }
}

/// Project a present schema for compatibility comparison and preserve its
/// presence envelope.
fn compatible_presence(presence: &Value) -> Value {
    let mut result = presence.clone();
    if result["present"] == true
        && let Some(value) = result.get_mut("value")
    {
        crate::utils::canonicalize_schema_value(value);
        *value = semantic_attributes(value);
    }
    result
}

/// Sort a whole enum keyword by canonical literal representation. Objects
/// remain opaque enum values, including keys named like schema annotations.
fn compatible_enum_presence(presence: &Value) -> Value {
    let mut result = presence.clone();
    if result["present"] == true
        && let Some(Value::Array(values)) = result.get_mut("value")
    {
        values.sort_by_key(diff::json::canonical_json);
    }
    result
}

/// Compare OpenAPI contracts through the neutral change model. Existing
/// operation-specific severity rules are reused, not inferred from neutral kind.
/// Named type facts inherit their strictest exact directional use verdict;
/// unmatched facts remain review.
///
/// Duplicate entity IDs in an adapted surface are returned as an error.
/// Operations match by exact method and path; see [`diff_with`] for moves.
pub fn diff(old: &ApiDocumentation, new: &ApiDocumentation) -> anyhow::Result<Vec<Change>> {
    diff_with(old, new, diff::EndpointMatching::Exact)
}

/// [`diff()`] with explicit operation matching.
///
/// With [`diff::EndpointMatching::Moves`], an operation paired across a path
/// move ([`diff::diff_with`]) emits one breaking `operation_moved` fact whose
/// subject is the operation at its **new** coordinate, with the old method,
/// path, pairing rule, differing operationIds and old entity ID
/// (`from_operation`) in details. Inner facts (arguments, results, schema,
/// deprecation, pagination) compare the pair as one operation and follow the
/// exact-mode sides: removals (`argument_removed`, `result_removed`,
/// `field_removed`, `enum_value_removed`) use old-side subjects and native
/// locations, which resolve in the old surface; additions and changed facts
/// use the new-side ones, which resolve in the new surface.
pub fn diff_with(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: diff::EndpointMatching,
) -> anyhow::Result<Vec<Change>> {
    diff_with_extensions(old, new, matching, &[])
}

/// [`diff_with`] with opt-in `x-*` vendor-extension metadata attached to
/// operation-scoped [`Change`] records (`diff --include-extensions`). Neither
/// [`change_id`] nor verdicts are affected.
pub fn diff_with_extensions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: diff::EndpointMatching,
    include_extensions: &[String],
) -> anyhow::Result<Vec<Change>> {
    let resolver = PairResolver::for_docs(old, new);
    let legacy = diff::diff_with_resolver(old, new, matching, &resolver);
    diff_from_without_surfaces_with_extensions(old, new, &legacy, &resolver, include_extensions)
        .map(|(changes, _)| changes)
}

/// [`diff_with`] over an already computed endpoint diff of the same specs, so
/// callers that also render it compute operation moves once.
///
/// `resolver` must be built over the same two specs' schemas; moved operations
/// only re-key endpoints, so it serves the aligned old copy too.
#[cfg(test)]
pub(crate) fn diff_from(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
) -> anyhow::Result<Vec<Change>> {
    diff_from_without_surfaces_with_extensions(old, new, legacy, resolver, &[])
        .map(|(changes, _)| changes)
}

/// [`diff_from_surfaces_with_extensions`] without building full [`Contract`]
/// surfaces (`diff --format markdown` and `diff --format json --omit-surfaces`).
/// Produces identical changes, IDs, duplicate-ID errors, and [`json::Summary`].
pub(crate) fn diff_from_without_surfaces_with_extensions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    include_extensions: &[String],
) -> anyhow::Result<(Vec<Change>, super::json::Summary)> {
    // Moved operations: (method, old path) -> new path.
    let moved: HashMap<(&str, &str), &str> = legacy
        .changes
        .iter()
        .filter_map(|c| match &c.kind {
            diff::ChangeKind::EndpointMoved { from, .. } => Some((
                (from.method.as_str(), from.path.as_str()),
                c.endpoint.path.as_str(),
            )),
            _ => None,
        })
        .collect();
    // Re-key only the endpoints slice (never cloning `old.schemas` / `examples`)
    // so supplemental passes compare each moved pair as one operation.
    let aligned_endpoints;
    let old_endpoints: &[Endpoint] = if moved.is_empty() {
        &old.endpoints
    } else {
        let mut endpoints = old.endpoints.clone();
        for endpoint in &mut endpoints {
            if let Some(path) = moved.get(&(endpoint.method.as_str(), endpoint.path.as_str())) {
                endpoint.path = (*path).to_string();
            }
        }
        aligned_endpoints = endpoints;
        &aligned_endpoints
    };
    validate_unique_entity_ids(&old.services, old_endpoints, &new.services, &new.endpoints)?;
    let (mut changes, use_ops) =
        compare_aligned(old, old_endpoints, new, legacy, resolver, &moved)?;
    if !moved.is_empty() {
        restore_removal_sides_direct(&mut changes, old, new, &moved);
    }
    if !include_extensions.is_empty() {
        attach_change_extensions(&mut changes, old, new, &moved, include_extensions);
    }
    let summary = summarize_openapi(old, new, &changes, &use_ops);
    Ok((changes, summary))
}

/// [`diff_from`], also returning the old and new surfaces ([`adapt`]) it
/// built, so a caller that serializes them does not adapt each spec again.
pub(crate) fn diff_from_surfaces_with_extensions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    include_extensions: &[String],
) -> anyhow::Result<(Vec<Change>, Contract, Contract)> {
    let (changes, _) =
        diff_from_without_surfaces_with_extensions(old, new, legacy, resolver, include_extensions)?;
    let old_surface = adapt_with_extensions(old, include_extensions);
    let new_surface = adapt_with_extensions(new, include_extensions);
    Ok((changes, old_surface, new_surface))
}

fn method_lower(method: &str) -> Cow<'_, str> {
    match method {
        "GET" | "get" => Cow::Borrowed("get"),
        "POST" | "post" => Cow::Borrowed("post"),
        "PUT" | "put" => Cow::Borrowed("put"),
        "DELETE" | "delete" => Cow::Borrowed("delete"),
        "PATCH" | "patch" => Cow::Borrowed("patch"),
        "OPTIONS" | "options" => Cow::Borrowed("options"),
        "HEAD" | "head" => Cow::Borrowed("head"),
        "TRACE" | "trace" => Cow::Borrowed("trace"),
        other => Cow::Owned(other.to_lowercase()),
    }
}

/// Direct equivalent of `contract::compare`'s duplicate entity ID validation for
/// OpenAPI `types` (`Service`, `Type`) and `operations` (`Operation`,
/// `Argument`, `Result`, `Field`). `Type` (`IndexMap`) and `Result` (`IndexMap`)
/// keys are unique by construction, and `schema_nodes`'s prefix-free RFC 6901
/// grammar makes `Field` IDs unique whenever `Operation` and `Argument` IDs are.
/// Only formats `entity_id` on the error path.
fn validate_unique_entity_ids(
    old_services: &[crate::models::Service],
    old_endpoints: &[Endpoint],
    new_services: &[crate::models::Service],
    new_endpoints: &[Endpoint],
) -> anyhow::Result<()> {
    for services in [old_services, new_services] {
        let mut seen: HashSet<&str> = HashSet::with_capacity(services.len());
        for service in services {
            if !seen.insert(service.name.as_str()) {
                let id = entity_id(
                    Format::Openapi,
                    EntityKind::Service,
                    &format!("/services/{}", escape(&service.name)),
                );
                anyhow::bail!("Duplicate contract entity ID: {id}");
            }
        }
    }
    let mut seen_params: HashSet<(&str, &str)> = HashSet::new();
    for endpoints in [old_endpoints, new_endpoints] {
        let mut seen_ops: HashSet<(&str, Cow<'_, str>)> = HashSet::with_capacity(endpoints.len());
        for endpoint in endpoints {
            if !seen_ops.insert((endpoint.path.as_str(), method_lower(&endpoint.method))) {
                let id = entity_id(
                    Format::Openapi,
                    EntityKind::Operation,
                    &operation_coordinate(endpoint),
                );
                anyhow::bail!("Duplicate contract entity ID: {id}");
            }
            seen_params.clear();
            for p in &endpoint.parameters {
                if !seen_params.insert((p.parameter_in.as_str(), p.name.as_str())) {
                    let id = entity_id(
                        Format::Openapi,
                        EntityKind::Argument,
                        &format!(
                            "{}/arguments/{}/{}",
                            operation_coordinate(endpoint),
                            escape(&p.parameter_in),
                            escape(&p.name)
                        ),
                    );
                    anyhow::bail!("Duplicate contract entity ID: {id}");
                }
            }
        }
    }
    Ok(())
}

/// Counts v2 summary totals directly over `original_old`, `new`, `changes`, and
/// the `use_id -> (path, method_lower)` map recorded while emitting component
/// facts, without constructing full `Contract` surfaces.
fn summarize_openapi(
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
    }
}

fn select_extensions(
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

fn attach_change_extensions(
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

/// Re-keys removal facts on moved operations from the aligned old copy (old
/// operation at the new path) back to the real old subject and native
/// location, so they resolve in the old surface exactly as in exact mode.
/// OpenAPI v2 facts only ever carry `Operation`, `Argument`, or `Result`
/// operation-scoped subjects, so only moved endpoints' IDs are mapped.
fn restore_removal_sides_direct(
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
        let aligned_root = format!("/paths/{}/{}", escape(new_path), method_lower(&ep.method));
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

fn value_change_presence(kind: &ValueChangeKind) -> (Value, Value) {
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

fn value_has_key(value: &Value, target: &str) -> bool {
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
fn schema_has_deprecated_key(schema: &Schema) -> bool {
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
        extensions,
    } = schema;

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
}

fn collect_ref_target_names(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(reference) = map.get("$ref").and_then(Value::as_str)
                && let Some(name) = reference
                    .strip_prefix("#/components/schemas/")
                    .or_else(|| reference.strip_prefix("#/definitions/"))
            {
                let decoded = crate::utils::decode_json_pointer_token(name).into_owned();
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
enum PointerKey {
    None,
    Str(String),
    Other(String),
}

fn pointer_key(details: &Value) -> PointerKey {
    match details.get("pointer") {
        None => PointerKey::None,
        Some(Value::String(s)) => PointerKey::Str(s.clone()),
        Some(v) => PointerKey::Other(canonical_json(v)),
    }
}

const SWAGGER_CONSTRAINT_SUFFIXES: [&str; 8] = [
    "/maximum",
    "/minimum",
    "/maxLength",
    "/minLength",
    "/maxItems",
    "/minItems",
    "/pattern",
    "/multipleOf",
];

fn pagination_inputs_equal(old_ep: &Endpoint, new_ep: &Endpoint, resolver: &PairResolver) -> bool {
    let mut old_ctrls = old_ep
        .parameters
        .iter()
        .filter(|p| p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str()));
    let mut new_ctrls = new_ep
        .parameters
        .iter()
        .filter(|p| p.parameter_in == "query" && PAGINATION_CONTROLS.contains(&p.name.as_str()));
    loop {
        match (old_ctrls.next(), new_ctrls.next()) {
            (None, None) => break,
            (Some(a), Some(b)) => {
                if a.name != b.name {
                    return false;
                }
                let same_schema = match (&a.schema, &b.schema) {
                    (Some(sa), Some(sb)) => schemas_identical(sa, sb),
                    (None, None) => a.extensions == b.extensions,
                    _ => false,
                };
                if !same_schema {
                    return false;
                }
            }
            _ => return false,
        }
    }
    let mut old_2xx = old_ep
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, schema)));
    let mut new_2xx = new_ep
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, schema)));
    loop {
        match (old_2xx.next(), new_2xx.next()) {
            (None, None) => return true,
            (Some((sa, schema_a)), Some((sb, schema_b))) => {
                if sa != sb || !resolver.schemas_equal(schema_a, schema_b) {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

/// Maps a `ve2_` use entity ID (`Argument` or `Result`) to its containing
/// operation's `(path, lowercase method)`.
type UseOperationMap = HashMap<String, (String, String)>;

/// The fact passes of [`diff_from`] directly over the IR (`old_endpoints` has
/// moved operations re-keyed to their new path), without constructing full
/// [`Contract`] surfaces. Returns `(changes, use_id -> (path, method_lower))`.
fn compare_aligned(
    old: &ApiDocumentation,
    old_endpoints: &[Endpoint],
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    moved: &HashMap<(&str, &str), &str>,
) -> anyhow::Result<(Vec<Change>, UseOperationMap)> {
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
    let mut use_id_cache: HashMap<&diff::SchemaUse, String> = HashMap::new();
    let mut use_ops: HashMap<String, (String, String)> = HashMap::new();

    for change in &legacy.changes {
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
            // Deprecation under keywords the legacy canonicalizer does not
            // walk is reported by the independent type facts.
            if !is_schema_deprecation_pointer(&value.pointer) {
                changes.push(component_fact(
                    component,
                    *direction,
                    *negated,
                    *fail_closed,
                    value,
                    uses,
                    diff::severity(change),
                    &mut use_id_cache,
                    &mut use_ops,
                ));
            }
            continue;
        }
        let (record_kind, record_details) = diff::json::json_kind_and_details(&change.kind);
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
        let mut details = Value::Object(record_details.0);
        let kind = match &change.kind {
            K::EndpointAdded => ChangeKind::OperationAdded,
            K::EndpointMoved { from, .. } => {
                details["from_operation"] = json!(entity_id(
                    Format::Openapi,
                    EntityKind::Operation,
                    &format!(
                        "/paths/{}/{}",
                        escape(&from.path),
                        method_lower(&from.method)
                    ),
                ));
                ChangeKind::OperationMoved
            }
            K::EndpointRemoved { .. } => ChangeKind::OperationRemoved,
            K::OperationIdChanged { .. } => ChangeKind::OperationRenamed,
            K::DeprecatedChanged { .. } => ChangeKind::DeprecatedChanged,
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
            extensions: None,
        };
        c.refresh_id();
        changes.push(c);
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
                details: json!({}),
                uses: Vec::new(),
                extensions: None,
            };
            fact.refresh_id();
            changes.push(fact);
        }
    }

    // Built lazily only when at least one surviving modified Type emits edits.
    type TypeEditIndex<'l> = HashMap<(&'l str, &'l str), Vec<(Value, Severity)>>;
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
                details: json!({}),
                uses: Vec::new(),
                extensions: None,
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
        let mut values = Vec::new();
        diff::diff_values(
            &semantic_attributes(&old_val),
            &semantic_attributes(&new_val),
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
                    map.entry((component.old.as_str(), edit.pointer.as_str()))
                        .or_default()
                        .push((
                            json!(diff::json::json_schema_change(edit)),
                            verdict(diff::severity(change)),
                        ));
                }
                map
            });
            for value in values {
                let (before, after) = value_change_presence(&value.kind);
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
                let matches = |left: &Value, right: &Value| {
                    left == right
                        || (schema_position
                            && compatible_presence(left) == compatible_presence(right))
                        || (enum_keyword
                            && compatible_enum_presence(left) == compatible_enum_presence(right))
                };
                let severities = index
                    .get(&(name.as_str(), value.pointer.as_str()))
                    .into_iter()
                    .flatten()
                    .filter(|(edit, _)| {
                        matches(&edit["before"], &before) && matches(&edit["after"], &after)
                    })
                    .map(|(_, severity)| *severity);
                let severity = named_type_severity(severities);
                let details = json!({
                    "pointer": value.pointer,
                    "before": before,
                    "after": after
                });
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
                    details,
                    uses: Vec::new(),
                    extensions: None,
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
                }),
                uses: Vec::new(),
                extensions: None,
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
                details: json!({}),
                uses: Vec::new(),
                extensions: None,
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
                details: json!({}),
                uses: Vec::new(),
                extensions: None,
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
                    }),
                    uses: Vec::new(),
                    extensions: None,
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
                diff::diff_opaque_values(
                    &semantic_attributes(&old_val),
                    &semantic_attributes(&new_val),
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
                        }),
                        uses: Vec::new(),
                        extensions: None,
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
                diff::diff_opaque_values(
                    &semantic_attributes(&old_val),
                    &semantic_attributes(&new_val),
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
                        }),
                        uses: Vec::new(),
                        extensions: None,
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
            let mut values = Vec::new();
            diff::diff_values(
                &semantic_attributes(&old_val),
                &semantic_attributes(&new_val),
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
                    }),
                    uses: Vec::new(),
                    extensions: None,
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
            let (values, edges) = &*compared;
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
            let (values, edges) = &*compared;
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
                    },
                    uses: Vec::new(),
                    extensions: None,
                };
                c.refresh_id();
                changes.push(c);
            }
        }
    }
    Ok((changes, use_ops))
}

/// The neutral fact for one shared-component change (#181): subject the named
/// type (the old one for a removal, so it resolves in the old surface, else
/// the new one), the legacy directional verdict, and the reaching uses as
/// context. Its ID hashes the component, direction and schema change, never
/// the uses, so it does not depend on which operations reach the component.
#[allow(clippy::too_many_arguments)]
fn component_fact<'u>(
    component: &diff::ComponentRef,
    direction: diff::Direction,
    negated: bool,
    fail_closed: Option<diff::FailClosed>,
    change: &ValueChange,
    uses: &'u [diff::SchemaUse],
    severity: diff::Severity,
    use_id_cache: &mut HashMap<&'u diff::SchemaUse, String>,
    use_ops: &mut HashMap<String, (String, String)>,
) -> Change {
    let kind = if change.pointer == "/type" {
        ChangeKind::TypeKindChanged
    } else {
        schema_kind(change, false)
    };
    let name = if matches!(
        kind,
        ChangeKind::FieldRemoved | ChangeKind::EnumValueRemoved
    ) {
        &component.old
    } else {
        &component.new
    };
    let coordinate = format!("/types/{}", escape(name));
    let mut entries = serde_json::Map::new();
    for (key, value) in diff::json::component_entries(component, negated, fail_closed) {
        entries.insert(key.into(), value);
    }
    entries.insert("direction".into(), json!(direction.as_str()));
    entries.insert(
        "schema_change".into(),
        json!(diff::json::json_schema_change(change)),
    );
    for use_ in uses {
        use_id_cache.entry(use_).or_insert_with(|| {
            let root = format!(
                "/paths/{}/{}",
                escape(&use_.endpoint.path),
                method_lower(&use_.endpoint.method)
            );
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
            use_ops.entry(id.clone()).or_insert_with(|| {
                (
                    use_.endpoint.path.clone(),
                    method_lower(&use_.endpoint.method).into_owned(),
                )
            });
            id
        });
    }
    let mut ids: Vec<String> = Vec::with_capacity(uses.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(uses.len());
    for use_ in uses {
        let id = use_id_cache[use_].as_str();
        if seen.insert(id) {
            ids.push(id.to_owned());
        }
    }
    let mut fact = Change {
        id: String::new(),
        subject: entity_id(Format::Openapi, EntityKind::Type, &coordinate),
        kind,
        severity: verdict(severity),
        impacts: vec!["source".into()],
        native: native(
            None,
            &format!("{coordinate}{}", change.pointer),
            None,
            None,
            false,
        ),
        // A change that fails closed has its own rule (Breaking unless the
        // table classifies it).
        native_kind: fail_closed
            .map_or("component_schema_changed", diff::FailClosed::native_kind)
            .into(),
        details: Value::Object(entries),
        uses: ids,
        extensions: None,
    };
    fact.refresh_id();
    fact
}

/// Deprecation changes inside the component pairs the uses reach (#181
/// review). The independent type facts compare each type's declared schema,
/// so they miss a deprecation that only the pair comparison sees: across a
/// reference retargeted from `A` to a differently named `B`, or inside a
/// reference that met an inline schema and was expanded in place. Each
/// reached pair is compared once for `deprecated` keywords and reported at
/// the new type (`old_component` in details when the names differ), with the
/// reaching uses as context, unless the type's own fact already says it.
fn component_deprecation_facts(
    changes: &mut Vec<Change>,
    resolver: &PairResolver,
    use_edges: Vec<(RefEdge, String)>,
) {
    let relevant =
        |edge: &RefEdge| edge.names.0 != edge.names.1 || !resolver.is_stable(&edge.names.0);
    let mut pairs: indexmap::IndexSet<(String, String)> = indexmap::IndexSet::new();
    let mut direct: Vec<Vec<String>> = Vec::new();
    let mut sources: Vec<Vec<usize>> = Vec::new();
    let intern = |names: (String, String),
                  pairs: &mut indexmap::IndexSet<(String, String)>,
                  direct: &mut Vec<Vec<String>>,
                  sources: &mut Vec<Vec<usize>>| {
        let (index, added) = pairs.insert_full(names);
        if added {
            direct.push(Vec::new());
            sources.push(Vec::new());
        }
        index
    };
    for (edge, subject) in use_edges.into_iter().filter(|(edge, _)| relevant(edge)) {
        let index = intern(edge.names, &mut pairs, &mut direct, &mut sources);
        if !direct[index].contains(&subject) {
            direct[index].push(subject);
        }
    }
    if pairs.is_empty() {
        return;
    }
    // Store only pairs that actually yield deprecation `ValueChange`s, dropping
    // localized schema trees immediately so peak RSS stays bounded.
    let mut dep_changes: Vec<(usize, Vec<ValueChange>)> = Vec::new();
    let mut direct_targets: Vec<String> = Vec::new();
    let mut next = 0;
    while next < pairs.len() {
        let (old, new) = pairs.get_index(next).expect("interned").clone();
        if old == new && !resolver.is_component_modified(&old) {
            let comp = resolver.old.component_value_rc(&old);
            direct_targets.clear();
            if resolver.direct_self_edges(&comp, &mut direct_targets) {
                for target_name in direct_targets.drain(..) {
                    let target = intern(
                        (target_name.clone(), target_name),
                        &mut pairs,
                        &mut direct,
                        &mut sources,
                    );
                    if !sources[target].contains(&next) {
                        sources[target].push(next);
                    }
                }
                next += 1;
                continue;
            }
            direct_targets.clear();
        }
        let mut edges = Vec::new();
        let old_val = resolver.old.component_value_rc(&old);
        let new_val = resolver.new.component_value_rc(&new);
        let (left, right) = resolver.localize(&old_val, &new_val, &mut edges);
        for edge in edges.into_iter().filter(relevant) {
            let target = intern(edge.names, &mut pairs, &mut direct, &mut sources);
            if !sources[target].contains(&next) {
                sources[target].push(next);
            }
        }
        if value_has_key(&left, "deprecated") || value_has_key(&right, "deprecated") {
            let mut values = Vec::new();
            diff::diff_values(
                &semantic_attributes(&left),
                &semantic_attributes(&right),
                &mut String::new(),
                &mut values,
            );
            values.retain(|v| is_schema_deprecation_pointer(&v.pointer));
            if !values.is_empty() {
                dep_changes.push((next, values));
            }
        }
        next += 1;
    }
    for (index, values) in dep_changes {
        let (old, new) = pairs.get_index(index).expect("interned");
        // Every use whose reference closure contains this pair.
        let mut visited = vec![false; pairs.len()];
        let mut stack = vec![index];
        visited[index] = true;
        let mut uses: Vec<String> = Vec::new();
        while let Some(pair) = stack.pop() {
            for subject in &direct[pair] {
                if !uses.contains(subject) {
                    uses.push(subject.clone());
                }
            }
            for &source in &sources[pair] {
                if !visited[source] {
                    visited[source] = true;
                    stack.push(source);
                }
            }
        }
        // Deterministic, whatever order the closure was walked in.
        uses.sort();
        let coordinate = format!("/types/{}", escape(new));
        let subject = entity_id(Format::Openapi, EntityKind::Type, &coordinate);
        for value in values {
            let (before, after) = value_change_presence(&value.kind);
            let mut fact = Change {
                id: String::new(),
                subject: subject.clone(),
                kind: ChangeKind::DeprecatedChanged,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(
                    None,
                    &format!("{coordinate}{}", value.pointer),
                    None,
                    None,
                    false,
                ),
                native_kind: "schema_deprecation".into(),
                details: {
                    let mut details = json!({"component": new});
                    if old != new {
                        details["old_component"] = json!(old);
                    }
                    details["pointer"] = json!(value.pointer);
                    details["before"] = before;
                    details["after"] = after;
                    details
                },
                uses: uses.clone(),
                extensions: None,
            };
            // The new type's own fact already says the same (B gained the
            // keyword and A never had it there): report it once.
            let own = changes.iter().any(|existing| {
                existing.kind == ChangeKind::DeprecatedChanged
                    && existing.subject == fact.subject
                    && existing.details.get("old_component").is_none()
                    && ["pointer", "before", "after"]
                        .iter()
                        .all(|key| existing.details.get(*key) == fact.details.get(*key))
            });
            if !own {
                fact.refresh_id();
                changes.push(fact);
            }
        }
    }
}

/// The deprecation facts of one media type of a body or response compared
/// media type by media type (#154): its two schemas, localized like any use,
/// its edges collected for `component_deprecation_facts`, and `media_type` in
/// each fact's details.
#[allow(clippy::too_many_arguments)]
fn use_deprecations(
    changes: &mut Vec<Change>,
    seen: &mut DeprecationsSeen,
    use_edges: &mut Vec<(RefEdge, String)>,
    deprecations: &mut DeprecationMemo,
    resolver: &PairResolver,
    endpoint: &Endpoint,
    subject: &str,
    left: &Value,
    right: &Value,
    (parameter_in, status): (Option<String>, Option<String>),
    media_type: Option<&str>,
) {
    let compared = deprecation_values(deprecations, resolver, left, right);
    let (values, edges) = &*compared;
    use_edges.extend(edges.iter().map(|edge| (edge.clone(), subject.to_string())));
    append_deprecation_facts(
        changes,
        seen,
        subject,
        endpoint,
        values,
        parameter_in,
        status,
        media_type,
    );
}

/// The `deprecated` changes between two use schemas, localized, and the
/// edges localizing them recorded, per pair of schemas already compared, by
/// the pair's exact JSON text (#196): every use that compares the same pair
/// (a request and its response bodies, each media type, each endpoint
/// sharing a body) shares one walk.
type DeprecationMemo = HashMap<(String, String), Rc<(Vec<ValueChange>, Vec<RefEdge>)>>;

/// The `deprecated` changes between two use schemas once localized, and the
/// edges localizing them records (see [`DeprecationMemo`]).
fn deprecation_values(
    memo: &mut DeprecationMemo,
    resolver: &PairResolver,
    left: &Value,
    right: &Value,
) -> Rc<(Vec<ValueChange>, Vec<RefEdge>)> {
    let key = (left.to_string(), right.to_string());
    if let Some(compared) = memo.get(&key) {
        return Rc::clone(compared);
    }
    let mut edges = Vec::new();
    let (left, right) = resolver.localize(left, right, &mut edges);
    let mut values = Vec::new();
    if value_has_key(&left, "deprecated") || value_has_key(&right, "deprecated") {
        diff::diff_values(
            &semantic_attributes(&left),
            &semantic_attributes(&right),
            &mut String::new(),
            &mut values,
        );
        values.retain(|value| is_schema_deprecation_pointer(&value.pointer));
    }
    let compared = Rc::new((values, edges));
    memo.insert(key, Rc::clone(&compared));
    compared
}

/// Where a deprecation fact is, as [`append_deprecation_facts`] dedups:
/// its pointer, then its native coordinate's method, path, parameter
/// location and status.
type DeprecationPlace = (String, String, String, Option<String>, Option<String>);

/// The deprecation facts in `changes` by [`DeprecationPlace`] (#196), so
/// that deduplicating a new fact compares it only with the facts at its
/// place: scanning every change per fact was quadratic, and a cut walk
/// reports hundreds of thousands. It indexes exactly the changes that scan
/// could match (deprecation facts with a string pointer and an OpenAPI
/// coordinate naming a method and path), and [`Self::push`] keeps it in
/// step with `changes`.
struct DeprecationsSeen {
    by_place: HashMap<DeprecationPlace, Vec<usize>>,
}

#[cfg(test)]
thread_local! {
    /// Existing facts [`append_deprecation_facts`] compared a new fact with,
    /// so tests can pin that it compares only those at the fact's place.
    static DEPRECATION_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl DeprecationsSeen {
    /// The index of the changes reported so far.
    fn new(changes: &[Change]) -> Self {
        let mut seen = DeprecationsSeen {
            by_place: HashMap::new(),
        };
        for (index, change) in changes.iter().enumerate() {
            seen.index(index, change);
        }
        seen
    }

    fn place(change: &Change) -> Option<DeprecationPlace> {
        if change.kind != ChangeKind::DeprecatedChanged {
            return None;
        }
        let pointer = change.details.get("pointer")?.as_str()?;
        match &change.native {
            NativeLocation::Openapi {
                method: Some(method),
                path: Some(path),
                parameter_in,
                status,
                ..
            } => Some((
                pointer.to_string(),
                method.clone(),
                path.clone(),
                parameter_in.clone(),
                status.clone(),
            )),
            _ => None,
        }
    }

    fn index(&mut self, index: usize, change: &Change) {
        if let Some(place) = Self::place(change) {
            self.by_place.entry(place).or_default().push(index);
        }
    }

    /// Appends `change` to `changes`, indexing it.
    fn push(&mut self, changes: &mut Vec<Change>, change: Change) {
        self.index(changes.len(), &change);
        changes.push(change);
    }
}

/// The `deprecated` changes `values` between two localized use schemas
/// (from [`deprecation_values`]) as facts on `subject`, skipping one
/// already reported at the same place. With a media type (#154) it is in
/// the details, and a fact is already reported when one on the same
/// subject at the same place names no media type or the same one.
#[allow(clippy::too_many_arguments)]
fn append_deprecation_facts(
    changes: &mut Vec<Change>,
    seen: &mut DeprecationsSeen,
    subject: &str,
    endpoint: &Endpoint,
    values: &[ValueChange],
    parameter_in: Option<String>,
    status: Option<String>,
    media_type: Option<&str>,
) {
    for value in values {
        let (before, after) = match &value.kind {
            ValueChangeKind::Added(v) => {
                (json!({"present":false}), json!({"present":true,"value":v}))
            }
            ValueChangeKind::Removed(v) => {
                (json!({"present":true,"value":v}), json!({"present":false}))
            }
            ValueChangeKind::Changed { old, new } => (
                json!({"present":true,"value":old}),
                json!({"present":true,"value":new}),
            ),
        };
        let native = native(
            Some(endpoint),
            &value.pointer,
            parameter_in.clone(),
            status.clone(),
            true,
        );
        let mut details = json!({"pointer":value.pointer,"before":before,"after":after});
        if let Some(media_type) = media_type {
            details["media_type"] = json!(media_type);
        }
        let mut change = Change {
            id: String::new(),
            subject: subject.into(),
            kind: ChangeKind::DeprecatedChanged,
            severity: Severity::Review,
            impacts: vec!["source".into()],
            native,
            native_kind: "schema_deprecation".into(),
            details,
            uses: Vec::new(),
            extensions: None,
        };
        change.refresh_id();
        // Every fact at this place has this kind, pointer, method, path,
        // parameter location and status; the media type decides the rest.
        let place = (
            value.pointer.clone(),
            endpoint.method.clone(),
            endpoint.path.clone(),
            parameter_in.clone(),
            status.clone(),
        );
        let at_place = seen.by_place.get(&place).map_or(&[][..], Vec::as_slice);
        let reported = at_place.iter().any(|&index| {
            #[cfg(test)]
            DEPRECATION_COMPARISONS.with(|count| count.set(count.get() + 1));
            let existing = &changes[index];
            media_type.is_none()
                || (existing.subject == change.subject
                    && existing
                        .details
                        .get("media_type")
                        .is_none_or(|seen| seen == &json!(media_type)))
        });
        if !reported {
            seen.push(changes, change);
        }
    }
}

fn first_body_name(endpoint: &Endpoint) -> Option<&str> {
    endpoint
        .parameters
        .iter()
        .find(|parameter| parameter.parameter_in == "body")
        .map(|parameter| parameter.name.as_str())
}

/// The name of the body parameter the parser made for `media_type`.
fn media_body_name<'a>(endpoint: &'a Endpoint, media_type: &str) -> Option<&'a str> {
    endpoint
        .parameters
        .iter()
        .find(|parameter| {
            parameter.parameter_in == "body" && parameter.media_type.as_deref() == Some(media_type)
        })
        .map(|parameter| parameter.name.as_str())
}

fn body_argument_id(endpoint: &Endpoint, name: &str) -> String {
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

/// True when `pointer` addresses a schema `deprecated` keyword.
///
/// Name maps (`properties`, `patternProperties`, `definitions`, `$defs`) and
/// composition lists (`allOf`, `oneOf`, `anyOf`) consume the next token.
/// Single-schema keywords (`items`, `not`, `additionalProperties`, `if`,
/// `then`, `else`) are already inside the child schema, so that token is
/// tested. `schema` is the argument-attribute wrapper around a body schema.
fn is_schema_deprecation_pointer(pointer: &str) -> bool {
    is_schema_keyword_pointer(pointer, "deprecated")
}

fn is_schema_keyword_pointer(pointer: &str, keyword: &str) -> bool {
    let Some(path) = pointer.strip_prefix('/') else {
        return false;
    };
    if path.is_empty() {
        return false;
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Node {
        Schema,
        Name,
        Index,
        Opaque,
    }
    let mut node = Node::Schema;
    for token in path.split('/').map(crate::utils::decode_json_pointer_token) {
        if node == Node::Schema && token == keyword {
            return true;
        }
        node = match node {
            Node::Schema => match &*token {
                "properties" | "patternProperties" | "definitions" | "$defs" => Node::Name,
                "allOf" | "oneOf" | "anyOf" => Node::Index,
                "items" | "not" | "additionalProperties" | "if" | "then" | "else" | "schema" => {
                    Node::Schema
                }
                _ => Node::Opaque,
            },
            Node::Name | Node::Index => Node::Schema,
            Node::Opaque => Node::Opaque,
        };
    }
    false
}
/// Request controls that establish an endpoint as possibly paginated. Names are
/// exact (unchanged since 2.0.0, so existing evidence and IDs are stable).
const PAGINATION_CONTROLS: &[&str] = &[
    "page",
    "size",
    "pageSize",
    "page_size",
    "pageToken",
    "page_token",
    "cursor",
    "limit",
    "offset",
];
/// The exact top-level continuation names 2.0.0 recognised. A match on these
/// keeps the 2.0.0 evidence shape (see [`pagination`]).
const LEGACY_CONTINUATIONS: &[&str] = &[
    "nextPageToken",
    "next_page_token",
    "nextPage",
    "next_page",
    "nextCursor",
    "next_cursor",
];
/// Controls that carry a continuation token back to the server; they
/// corroborate a generically named continuation field.
const TOKEN_CONTROLS: &[&str] = &["cursor", "pageToken", "page_token"];
/// Continuation field names that are specific enough on their own, compared
/// after [`pagination_key`] normalisation.
const SPECIFIC_CONTINUATIONS: &[&str] = &[
    "nextpagetoken",
    "nextpage",
    "nextcursor",
    "nextpagecursor",
    "nexttoken",
    "nextmarker",
    "nextlink",
    "nexturl",
    "nextpageurl",
    "nextpagelink",
    "aftercursor",
    "continuationtoken",
    "continuation",
    "lastevaluatedkey",
    "odatanextlink",
];
/// Common words that are continuations only with corroboration: a string
/// field (not a date) plus a token request control or an end-of-results flag.
const GENERIC_CONTINUATIONS: &[&str] = &["cursor", "next", "after", "marker"];
/// Boolean end-of-results (or more-results) flags: supporting evidence only.
const END_FLAGS: &[&str] = &[
    "hasmore",
    "hasnext",
    "hasnextpage",
    "hasmoreresults",
    "moreresults",
    "endofstream",
    "endofresults",
    "islast",
    "islastpage",
    "lastpage",
    "complete",
    "iscomplete",
    "done",
    "drained",
    "truncated",
    "istruncated",
];

/// Case-insensitive name key ignoring `_`, `-`, `@` and `.` separators, so
/// `next_cursor`, `nextCursor` and `@odata.nextLink` compare by their words.
fn pagination_key(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '_' | '-' | '@' | '.'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn schema_has_type(schema: &Value, ty: &str) -> bool {
    match schema.get("type") {
        Some(Value::String(t)) => t == ty,
        Some(Value::Array(types)) => types.iter().any(|t| t == ty),
        _ => false,
    }
}

/// A schema-less (Swagger 2 non-body) parameter's keywords as a JSON object
/// with sorted keys. `extensions` is a `HashMap`, and `preserve_order` would
/// otherwise serialize its random iteration order, making v2 JSON bytes vary
/// between runs (IDs hash canonical JSON and were already stable).
fn extensions_value(extensions: &HashMap<String, Value>) -> Value {
    let mut entries: Vec<(&String, &Value)> = extensions.iter().collect();
    entries.sort_by_key(|(key, _)| *key);
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

/// A generic continuation must be an opaque string, not a timestamp filter.
fn opaque_string(schema: &Value) -> bool {
    schema_has_type(schema, "string")
        && !schema
            .get("format")
            .and_then(Value::as_str)
            .is_some_and(|f| matches!(f, "date" | "date-time" | "time"))
}

/// JSON levels of a 2xx response schema that [`pagination`] reads: the root's
/// `properties` (level 1) map property schemas (level 2), whose `type` and
/// `properties` (level 3) it reads, and those child schemas (level 4), whose
/// `type` and `format` it reads. Objects at level 5 and below are never
/// inspected, so they are left unresolved: fully inlining a list response
/// (`data: array of a cross-linked object`) can be enormous. Raise this if
/// `pagination` ever reads deeper; `pagination_reads_only_the_shallow_levels`
/// fails if the two drift apart.
#[cfg(test)]
const PAGINATION_LEVELS: usize = 5;

/// Inferred OpenAPI pagination evidence for one operation, or `None`.
///
/// Requires at least one exact [`PAGINATION_CONTROLS`] query parameter and a
/// 2xx response whose ref-resolved schema has a direct array property and a
/// continuation field, at the top level or one object level down
/// (`links/next`). Specific names qualify alone; generic names need a token
/// control or an end flag. Evidence records the controls and, per response,
/// the matched continuation paths (top-level names bare, nested ones as
/// pointer tokens joined by `/`), plus `generic_continuation` and `end_flags`
/// keys only when present.
///
/// Stability: when the 2.0.0 rule (a top-level property whose `type` is the
/// string `"array"` plus one of [`LEGACY_CONTINUATIONS`] at the top level)
/// matches any response, the evidence is exactly the 2.0.0 evidence, built from
/// only the responses that rule matched. The broader rules apply only when it
/// matches none. This is per side: a 2.0.0 fact keeps its `vc2_` ID when the
/// rule matches both sides, or one side while this returns `None` for the
/// other. If the other side has broader-only evidence, it replaces 2.0.0's
/// `null` and the fact's ID changes (pinned by
/// `evidence_2_0_0_on_one_side_with_broader_evidence_on_the_other_changes_the_id`).
fn pagination(e: &Endpoint, resolver: &DocResolver) -> Option<Value> {
    pagination_with(e, &|schema| resolver.resolve_for_pagination(schema))
}

/// [`pagination`] with the 2xx response resolution supplied by the caller,
/// so `pagination_reads_only_the_shallow_levels` can check that full and
/// shallow resolution yield the same evidence.
fn pagination_with(e: &Endpoint, resolve: &dyn Fn(&Schema) -> Value) -> Option<Value> {
    let query = || e.parameters.iter().filter(|p| p.parameter_in == "query");
    let mut controls: Vec<Value> = query()
        .filter(|p| PAGINATION_CONTROLS.contains(&p.name.as_str()))
        .map(|p| {
            json!({"name":p.name,"schema":semantic_attributes(&p.schema.as_ref().map(schema_value).unwrap_or_else(||extensions_value(&p.extensions)))})
        })
        .collect();
    controls.sort_by_key(canonical_json);
    if controls.is_empty() {
        return None;
    }
    let resolved: Vec<(&String, Value)> = e
        .responses
        .iter()
        .filter(|(s, _)| s.starts_with('2'))
        .filter_map(|(s, r)| crate::markdown::response_schema(r).map(|schema| (s, resolve(schema))))
        .collect();
    let mut legacy: Vec<Value> = resolved
        .iter()
        .filter_map(|(s, value)| {
            let properties = value.get("properties")?.as_object()?;
            let list = properties
                .values()
                .any(|v| v.get("type").is_some_and(|t| t == "array"));
            let mut continuation: Vec<&String> = properties
                .keys()
                .filter(|key| LEGACY_CONTINUATIONS.contains(&key.as_str()))
                .collect();
            continuation.sort();
            (list && !continuation.is_empty())
                .then(|| json!({"status":s,"continuation":continuation}))
        })
        .collect();
    if !legacy.is_empty() {
        legacy.sort_by_key(canonical_json);
        return Some(json!({"controls":controls,"responses":legacy}));
    }
    let token_control = query().any(|p| TOKEN_CONTROLS.contains(&p.name.as_str()));
    let mut responses: Vec<Value> = resolved
        .iter()
        .filter_map(|(s, value)| {
            let properties = value.get("properties")?.as_object()?;
            let list = properties.values().any(|v| schema_has_type(v, "array"));
            if !list {
                return None;
            }
            // Candidate `(path, key, schema)`: direct properties, then one
            // object level down.
            let mut fields: Vec<(String, String, &Value)> = vec![];
            for (name, schema) in properties {
                fields.push((name.clone(), pagination_key(name), schema));
                if let Some(inner) = schema.get("properties").and_then(Value::as_object) {
                    for (child, schema) in inner {
                        let path = format!("{}/{}", escape(name), escape(child));
                        fields.push((path, pagination_key(child), schema));
                    }
                }
            }
            let select = |accept: &dyn Fn(&str, &Value) -> bool| -> Vec<String> {
                let mut paths: Vec<String> = fields
                    .iter()
                    .filter(|(_, key, schema)| accept(key, schema))
                    .map(|(path, _, _)| path.clone())
                    .collect();
                paths.sort();
                paths
            };
            let end_flags = select(&|key, schema| {
                schema_has_type(schema, "boolean") && END_FLAGS.contains(&key)
            });
            let mut specific = select(&|key, _| SPECIFIC_CONTINUATIONS.contains(&key));
            let corroborated = token_control || !end_flags.is_empty();
            let generic = select(&|key, schema| {
                corroborated && opaque_string(schema) && GENERIC_CONTINUATIONS.contains(&key)
            });
            if specific.is_empty() && generic.is_empty() {
                return None;
            }
            specific.extend(generic.iter().cloned());
            specific.sort();
            let mut evidence = json!({"status":s,"continuation":specific});
            if !generic.is_empty() {
                evidence["generic_continuation"] = json!(generic);
            }
            if !end_flags.is_empty() {
                evidence["end_flags"] = json!(end_flags);
            }
            Some(evidence)
        })
        .collect();
    responses.sort_by_key(canonical_json);
    (!responses.is_empty()).then(|| json!({"controls":controls,"responses":responses}))
}

/// `(confidence, evidence_rule)` for one side's evidence. A generic
/// continuation needs one corroboration to be inferred at all; an end-of-results
/// flag beyond that minimum raises confidence to `corroborated`. Never
/// `declared`: OpenAPI has no pagination declaration.
fn pagination_strength(evidence: &Value) -> (&'static str, String) {
    let responses = evidence["responses"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    // The strongest response: specific names beat generic-only ones.
    let specific = responses.iter().any(|r| {
        r["continuation"].as_array().map_or(0, Vec::len)
            > r["generic_continuation"].as_array().map_or(0, Vec::len)
    });
    let end_flag = responses.iter().any(|r| r.get("end_flags").is_some());
    let token = evidence["controls"].as_array().is_some_and(|controls| {
        controls.iter().any(|c| {
            c["name"]
                .as_str()
                .is_some_and(|n| TOKEN_CONTROLS.contains(&n))
        })
    });
    let mut rule = String::from("list+request_controls+");
    rule.push_str(if specific {
        "continuation"
    } else {
        "generic_continuation"
    });
    if !specific && token {
        rule.push_str("+token_control");
    }
    if end_flag {
        rule.push_str("+end_flag");
    }
    let corroborated = end_flag && (specific || token);
    (
        if corroborated {
            "corroborated"
        } else {
            "inferred"
        },
        rule,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn compatibility_projection_preserves_presence_and_literals() {
        use super::*;
        let absent = json!({"present":false});
        let null = json!({"present":true,"value":null});
        assert_ne!(compatible_presence(&absent), compatible_presence(&null));
        let schema = json!({"present":true,"value":{"type":"object","properties":{"deprecated":{"type":"string","deprecated":true}},"default":{"description":"data"}}});
        let projected = compatible_presence(&schema);
        assert_eq!(
            projected["value"]["properties"]["deprecated"],
            json!({"type":"string"})
        );
        assert_eq!(projected["value"]["default"]["description"], "data");
        assert!(!diff::is_schema_position("/enum/0"));
        assert!(!diff::is_schema_position("/default"));
        assert!(diff::is_schema_position("/properties/deprecated"));
    }

    use super::{PAGINATION_LEVELS, pagination_with};
    use crate::models::ApiDocumentation;
    use crate::resolve::DocResolver;
    use serde_json::{Value, json};

    /// Pagination evidence for every endpoint, resolving 2xx responses either
    /// fully or down to `levels` JSON levels.
    fn evidence(api: &ApiDocumentation, levels: usize) -> Vec<Option<Value>> {
        let resolver = DocResolver::new(&api.schemas);
        api.endpoints
            .iter()
            .map(|e| pagination_with(e, &|schema| resolver.resolve_shallow(schema, levels)))
            .collect()
    }

    /// Continuation, end-flag and list fields reached only through `$ref`s at
    /// JSON levels 2 to 6 of a 2xx response, under every pagination rule.
    fn deep_ref_spec() -> ApiDocumentation {
        let r = |name: &str| json!({"$ref": format!("#/components/schemas/{name}")});
        let responses = [
            r("Body"),
            json!({"allOf": [r("Body")]}),
            json!({"$ref": "#/components/schemas/Body", "description": "sibling"}),
            json!({"type": "object", "properties": {"items": r("List"), "meta": r("Meta")}}),
        ];
        let paths: serde_json::Map<String, Value> = responses
            .iter()
            .enumerate()
            .flat_map(|(i, response)| {
                ["page_token", "starting_after", "cursor"].map(|control| {
                    (
                        format!("/r{i}/{control}"),
                        json!({"get": {
                            "operationId": format!("r{i}_{control}"),
                            "parameters": [
                                {"name": "limit", "in": "query", "schema": {"type": "integer"}},
                                {"name": control, "in": "query", "schema": {"type": "string"}}
                            ],
                            "responses": {"200": {"description": "ok", "content": {"application/json": {"schema": response}}}}
                        }}),
                    )
                })
            })
            .collect();
        let spec = json!({
            "openapi": "3.0.3",
            "info": {"title": "Deep", "version": "1"},
            "paths": paths,
            "components": {"schemas": {
                "Tok": {"type": "string"},
                "Flag": {"type": "boolean"},
                "When": {"type": "string", "format": "date-time"},
                "Item": {"type": "object", "properties": {"id": r("Tok"), "self": r("Item")}},
                "List": {"type": "array", "items": r("Item")},
                "Meta": {"type": "object", "properties": {
                    "next_cursor": r("Tok"), "has_more": r("Flag"), "deep": r("Deep")
                }},
                "Deep": {"type": "object", "properties": {"cursor": r("Tok"), "next": r("Meta")}},
                "Body": {"type": "object", "properties": {
                    "data": r("List"), "page": r("Meta"), "next_page_token": r("Tok"),
                    "starting_after": r("When"), "is_last": r("Flag")
                }}
            }}
        });
        crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
    }

    #[test]
    fn pagination_reads_only_the_shallow_levels() {
        let mut specs = vec![("deep_ref_spec".to_string(), deep_ref_spec())];
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        for entry in std::fs::read_dir(fixtures).unwrap() {
            let path = entry.unwrap().path();
            if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("json" | "yaml")
            ) && let Ok(api) = crate::parse_openapi(&path)
            {
                specs.push((path.display().to_string(), api));
            }
        }
        assert!(specs.len() > 20, "fixtures were not found");
        for (name, api) in &specs {
            let resolver = DocResolver::for_doc(api);
            let targeted: Vec<Option<Value>> = api
                .endpoints
                .iter()
                .map(|e| pagination_with(e, &|schema| resolver.resolve_for_pagination(schema)))
                .collect();
            let shallow = evidence(api, PAGINATION_LEVELS);
            assert_eq!(
                shallow,
                evidence(api, usize::MAX),
                "{name}: pagination reads deeper than PAGINATION_LEVELS"
            );
            assert_eq!(
                targeted, shallow,
                "{name}: resolve_for_pagination disagrees with resolve_shallow"
            );
        }
        // Cyclic sibling `$ref` and unparsed definitions match `resolve_shallow`.
        let mut cyclic = deep_ref_spec();
        cyclic.schemas.insert(
            "SelfLoop".into(),
            serde_json::from_value(json!({
                "$ref": "#/components/schemas/SelfLoop",
                "type": "object",
                "properties": {
                    "items": {"$ref": "#/components/schemas/List"},
                    "next_cursor": {"$ref": "#/components/schemas/Tok"}
                }
            }))
            .unwrap(),
        );
        let loop_resolver = DocResolver::for_doc(&cyclic);
        let loop_schema = serde_json::from_value(json!({
            "$ref": "#/components/schemas/SelfLoop"
        }))
        .unwrap();
        let shallow_loop = loop_resolver.resolve_shallow(&loop_schema, PAGINATION_LEVELS);
        let targeted_loop = loop_resolver.resolve_for_pagination(&loop_schema);
        assert_eq!(
            targeted_loop["properties"]["items"]["type"],
            shallow_loop["properties"]["items"]["type"]
        );
        assert_eq!(
            targeted_loop["properties"]["next_cursor"]["type"],
            shallow_loop["properties"]["next_cursor"]["type"]
        );
        // The generated spec is sensitive to the cut: one level fewer loses
        // evidence, so the equality above is not vacuous.
        let deep = deep_ref_spec();
        let full = evidence(&deep, usize::MAX);
        assert!(full.iter().filter(|e| e.is_some()).count() >= 6, "{full:?}");
        assert_ne!(evidence(&deep, PAGINATION_LEVELS - 1), full);
    }

    /// The v2 deprecation pass, like the legacy diff, walks each schema pair
    /// once however many uses compare it (#196): without
    /// `deprecation_values`' memo it walks once per use.
    #[test]
    fn deprecation_pass_walks_each_pair_once() {
        let (old, new) = crate::diff::shared_pair::specs(4, 3);
        let resolver = crate::resolve::PairResolver::for_docs(&old, &new);
        let legacy = crate::diff::diff_with_resolver(
            &old,
            &new,
            crate::diff::EndpointMatching::Exact,
            &resolver,
        );
        let before = resolver.walks.get();
        let changes = super::diff_from(&old, &new, &legacy, &resolver).expect("diff");
        assert_eq!(resolver.walks.get() - before, 1, "24 uses of one pair");
        assert!(!changes.is_empty());
    }

    /// A deprecation fact is deduplicated against the facts at its place
    /// only (#196): scanning every change reported so far per fact was
    /// quadratic. 100 properties deprecated in two query parameters, a body
    /// and a response, the last two under 3 media types: 700 facts, the
    /// second parameter's 100 suppressed as duplicates of the first's, each
    /// new fact compared with at most the 2 others at its place, where a
    /// scan makes about 250,000 comparisons.
    #[test]
    fn deprecation_facts_are_deduplicated_by_place() {
        let properties = |deprecated: bool| -> Value {
            (0..100)
                .map(|i| {
                    let mut field = json!({"type": "string"});
                    if deprecated {
                        field["deprecated"] = json!(true);
                    }
                    (format!("p{i}"), field)
                })
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        let spec = |schemas: Value, body: Value| -> ApiDocumentation {
            let content: serde_json::Map<String, Value> =
                ["application/json", "application/xml", "text/plain"]
                    .iter()
                    .map(|media_type| (media_type.to_string(), json!({"schema": body})))
                    .collect();
            let doc = json!({
                "openapi": "3.0.0",
                "info": {"title": "t", "version": "1"},
                "paths": {"/x": {"post": {
                    "parameters": [
                        {"name": "a", "in": "query", "schema": body},
                        {"name": "b", "in": "query", "schema": body}
                    ],
                    "requestBody": {"content": content},
                    "responses": {"200": {"description": "ok", "content": content}}
                }}},
                "components": {"schemas": schemas}
            });
            crate::parse_openapi_bytes(doc.to_string().as_bytes(), "json", None)
                .expect("test spec parses")
        };
        let old = spec(
            json!({"Obj": {"type": "object", "properties": properties(false)}}),
            json!({"$ref": "#/components/schemas/Obj"}),
        );
        let new = spec(
            json!({}),
            json!({"type": "object", "properties": properties(true)}),
        );
        super::DEPRECATION_COMPARISONS.with(|count| count.set(0));
        let changes = super::diff(&old, &new).expect("diff");
        let facts = changes
            .iter()
            .filter(|change| change.native_kind == "schema_deprecation")
            .count();
        // Query parameter `b`'s 100 facts share `a`'s places and are
        // suppressed; the rest are the body's and response's 600.
        assert_eq!(facts, 700);
        let query_subjects: std::collections::BTreeSet<&str> = changes
            .iter()
            .filter(|change| {
                change.native_kind == "schema_deprecation"
                    && matches!(
                        &change.native,
                        super::NativeLocation::Openapi { parameter_in: Some(location), .. }
                            if location == "query"
                    )
            })
            .map(|change| change.subject.as_str())
            .collect();
        assert_eq!(query_subjects.len(), 1, "only `a` reports");
        let compared = super::DEPRECATION_COMPARISONS.with(std::cell::Cell::get);
        assert!(
            compared > 0 && compared <= 2 * facts,
            "{compared} comparisons"
        );
    }
}
