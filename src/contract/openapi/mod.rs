//! OpenAPI adapter. Legacy endpoint diff rules are retained; independent named
//! type facts inherit matching directional use verdicts when available.
mod components;
mod descriptions;
mod extensions;
mod facts;
mod pagination;
mod pointers;
mod removal;
mod summary;
mod surface;
#[cfg(test)]
mod tests;

pub use surface::{adapt, adapt_with_extensions};

use surface::operation_coordinate;

use crate::contract::*;
use crate::diff::{self, ValueChange, ValueChangeKind};
use crate::resolve::PairResolver;
use crate::{ApiDocumentation, Endpoint};
#[cfg(test)]
use components::{DEPRECATION_COMPARISONS, USE_LISTS};
use extensions::{attach_change_extensions, extension_facts};
pub(crate) use facts::LegacyFactMap;

/// Whether this legacy row is a deprecation-pointer row that the fact pass
/// skips (its deprecation is reported by independent deprecation/type facts).
#[cfg(feature = "cli")]
pub(crate) fn is_skipped_deprecation_row(change: &diff::Change) -> bool {
    use diff::ChangeKind as K;
    match &change.kind {
        K::ComponentSchemaChanged { change, .. }
        | K::ParameterSchemaChanged { change, .. }
        | K::RequestSchemaChanged { change, .. }
        | K::ResponseSchemaChanged { change, .. } => is_schema_deprecation_pointer(&change.pointer),
        _ => false,
    }
}

/// Each service and named type of `doc`, as its entity ID and its name.
#[cfg(feature = "cli")]
pub(crate) fn service_and_type_names(
    doc: &ApiDocumentation,
) -> impl Iterator<Item = (String, String)> {
    let services = doc.endpoints.iter().flat_map(|e| &e.services);
    let services = services.collect::<HashSet<_>>().into_iter();
    let types = doc.schemas.keys().chain(doc.unparsed_schemas.keys());
    services
        .map(|name| (EntityKind::Service, "services", name))
        .chain(types.map(|name| (EntityKind::Type, "types", name)))
        .map(|(kind, root, name)| {
            let coordinate = format!("/{root}/{}", escape(name));
            (
                entity_id(Format::Openapi, kind, &coordinate),
                name.to_string(),
            )
        })
}
use facts::{compare_aligned, schema_kind};
#[cfg(test)]
use pagination::{PAGINATION_LEVELS, pagination_with};
#[cfg(test)]
use pointers::compatible_presence;
use pointers::is_schema_deprecation_pointer;
#[cfg(all(test, feature = "openapi"))]
pub(crate) use pointers::schema_key_role;
use removal::restore_removal_sides_direct;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use summary::summarize_openapi;
use surface::escape;

/// Conservative compatibility policy for context-free surface comparisons.
pub struct OpenApiAdapter;
impl Adapter for OpenApiAdapter {
    fn normalize_attributes(&self, subject: &Entity) -> Value {
        // Which references are declared is not known here.
        let mut value = semantic_attributes(&subject.attributes, &|_| false);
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
                &ValueChange::new(pointer, kind.clone()),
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

/// Parse an OpenAPI file and return its neutral surface.
pub fn parse(path: impl AsRef<std::path::Path>) -> anyhow::Result<Contract> {
    Ok(adapt(&crate::parse_openapi(path)?))
}

/// Parse OpenAPI bytes and return its neutral surface.
pub fn parse_bytes(bytes: &[u8], extension: &str) -> anyhow::Result<Contract> {
    Ok(adapt(&crate::parse_openapi_bytes(bytes, extension, None)?))
}

pub(super) fn verdict(s: diff::Severity) -> Severity {
    match s {
        diff::Severity::Breaking => Severity::Breaking,
        diff::Severity::NonBreaking => Severity::NonBreaking,
        diff::Severity::Review => Severity::Review,
    }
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
/// operation-scoped [`Change`] records (`diff --include-extensions`), plus one
/// [`ChangeKind::ExtensionChanged`] review fact for each named extension whose
/// value differs on an operation present on both sides (#272). Neither the
/// [`change_id`] nor the verdict of any other fact is affected.
pub fn diff_with_extensions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: diff::EndpointMatching,
    include_extensions: &[String],
) -> anyhow::Result<Vec<Change>> {
    diff_with_options(
        old,
        new,
        matching,
        include_extensions,
        DiffOptions::default(),
    )
}

/// [`diff_with_extensions`] with opt-in comparison facts (`DiffOptions`).
pub fn diff_with_options(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: diff::EndpointMatching,
    include_extensions: &[String],
    options: DiffOptions,
) -> anyhow::Result<Vec<Change>> {
    let resolver = PairResolver::for_docs(old, new);
    let (legacy, reach) =
        diff::diff_with_component_reach(old, new, matching, &resolver, options.report_descriptions);
    diff_from_without_surfaces_with_extensions(
        old,
        new,
        &legacy,
        &resolver,
        include_extensions,
        reach.as_ref(),
    )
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
    diff_from_without_surfaces_with_extensions(old, new, legacy, resolver, &[], None)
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
    reach: Option<&diff::ComponentReach>,
) -> anyhow::Result<(Vec<Change>, super::json::Summary)> {
    let (changes, summary, _) = diff_from_without_surfaces_with_extensions_with_legacy_map(
        old,
        new,
        legacy,
        resolver,
        include_extensions,
        reach,
    )?;
    Ok((changes, summary))
}

/// [`diff_from_without_surfaces_with_extensions`], also returning the legacy
/// row → v2 fact index map for the default OpenAPI Markdown legacy gate.
pub(crate) fn diff_from_without_surfaces_with_extensions_with_legacy_map(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    include_extensions: &[String],
    reach: Option<&diff::ComponentReach>,
) -> anyhow::Result<(Vec<Change>, super::json::Summary, LegacyFactMap)> {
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
    let (mut changes, mut use_ops, legacy_fact_map) =
        compare_aligned(old, old_endpoints, new, legacy, resolver, &moved)?;
    if let Some(reach) = reach {
        changes.extend(descriptions::description_facts(
            old,
            old_endpoints,
            new,
            reach,
            &mut use_ops,
            resolver,
        ));
    }
    if !include_extensions.is_empty() {
        changes.extend(extension_facts(
            old_endpoints,
            &new.endpoints,
            include_extensions,
        ));
    }
    if !moved.is_empty() {
        restore_removal_sides_direct(&mut changes, old, new, &moved);
    }
    if !include_extensions.is_empty() {
        attach_change_extensions(&mut changes, old, new, &moved, include_extensions);
    }
    let summary = summarize_openapi(old, new, &changes, &use_ops);
    Ok((changes, summary, legacy_fact_map))
}

/// [`diff_from`], also returning the old and new surfaces ([`adapt`]) it
/// built, so a caller that serializes them does not adapt each spec again.
pub(crate) fn diff_from_surfaces_with_extensions(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    legacy: &diff::SpecDiff,
    resolver: &PairResolver,
    include_extensions: &[String],
    reach: Option<&diff::ComponentReach>,
) -> anyhow::Result<(Vec<Change>, Contract, Contract)> {
    let (changes, _) = diff_from_without_surfaces_with_extensions(
        old,
        new,
        legacy,
        resolver,
        include_extensions,
        reach,
    )?;
    let old_surface = adapt_with_extensions(old, include_extensions);
    let new_surface = adapt_with_extensions(new, include_extensions);
    Ok((changes, old_surface, new_surface))
}

pub(super) fn method_lower(method: &str) -> Cow<'_, str> {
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
