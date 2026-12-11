//! JSON v2 envelope around neutral surfaces and facts.
use super::{Change, Contract, Severity};
#[cfg(feature = "openapi")]
use crate::diff::Deltas;
use crate::diff::json::{JsonDeltas, JsonGenerator};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// One side of a neutral comparison, including its full usable surface.
#[derive(Debug, Serialize, Deserialize)]
pub struct Side {
    /// Raw input SHA-256.
    pub file_sha256: String,
    /// Adapted contract.
    pub contract: Contract,
}
/// Neutral summary (counts are facts, including independent type facts).
#[derive(Debug, Serialize, Deserialize)]
pub struct Summary {
    /// Added operations.
    pub operations_added: usize,
    /// Removed operations.
    pub operations_removed: usize,
    /// Surviving changed operations (including argument/result facts and the
    /// uses of changed shared types).
    pub operations_changed: usize,
    /// Breaking facts.
    pub breaking: usize,
    /// Non-breaking facts.
    pub non_breaking: usize,
    /// Review facts.
    pub review: usize,
}
/// Machine-readable neutral contract v2.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonDiff {
    /// Always 2.
    pub schema_version: u8,
    /// Generator identity.
    pub generator: JsonGenerator,
    /// Old source and surface.
    pub old: Side,
    /// New source and surface.
    pub new: Side,
    /// Neutral counts.
    pub summary: Summary,
    /// Adapter-classified facts.
    pub changes: Vec<Change>,
    /// Optional existing OpenAPI report deltas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deltas: Option<JsonDeltas>,
    /// Problems with the inputs that the comparison worked around, such as a
    /// `definitions` entry that is not a valid schema (#188). Omitted when
    /// there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<JsonWarning>,
}

/// One problem with an input that the comparison worked around.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonWarning {
    /// What kind of problem: `unparsed_definition` (a `definitions` entry
    /// that is not a valid schema, compared as written).
    pub code: String,
    /// `old` or `new`.
    pub spec: String,
    /// Where in that spec, as a JSON pointer.
    pub pointer: String,
    /// A readable description.
    pub message: String,
}
impl JsonDiff {
    /// Whether the adapter classified any fact as breaking.
    pub fn has_breaking(&self) -> bool {
        self.summary.breaking > 0
    }

    /// Drop both contract surfaces (`diff --omit-surfaces`), keeping the
    /// hashes, summary, changes and deltas unchanged. The surfaces are freed
    /// here, before anything is serialised.
    pub fn without_surfaces(self) -> JsonDiffWithoutSurfaces {
        JsonDiffWithoutSurfaces {
            schema_version: self.schema_version,
            generator: self.generator,
            surfaces_omitted: true,
            old: SideDigest {
                file_sha256: self.old.file_sha256,
            },
            new: SideDigest {
                file_sha256: self.new.file_sha256,
            },
            summary: self.summary,
            changes: self.changes,
            deltas: self.deltas,
            warnings: self.warnings,
        }
    }
}

/// One side of a comparison whose surface was omitted: its input hash only.
#[derive(Debug, Serialize, Deserialize)]
pub struct SideDigest {
    /// Raw input SHA-256.
    pub file_sha256: String,
}

/// Contract v2 without the `old.contract` / `new.contract` surfaces
/// (`diff --format json --omit-surfaces`). Every other field, and every
/// `vc2_` / `ve2_` ID in `changes`, is identical to the [`JsonDiff`] of the
/// same comparison; the summary was counted over the full surfaces.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonDiffWithoutSurfaces {
    /// Always 2.
    pub schema_version: u8,
    /// Generator identity.
    pub generator: JsonGenerator,
    /// Always `true`: marks the surfaces as omitted on purpose, so a
    /// consumer can tell this shape from a truncated full document. The full
    /// shape never has this field.
    pub surfaces_omitted: bool,
    /// Old input hash.
    pub old: SideDigest,
    /// New input hash.
    pub new: SideDigest,
    /// Neutral counts.
    pub summary: Summary,
    /// Adapter-classified facts.
    pub changes: Vec<Change>,
    /// Optional existing OpenAPI report deltas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deltas: Option<JsonDeltas>,
    /// As [`JsonDiff::warnings`]; omitted when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<JsonWarning>,
}

impl JsonDiffWithoutSurfaces {
    /// Whether the adapter classified any fact as breaking.
    pub fn has_breaking(&self) -> bool {
        self.summary.breaking > 0
    }
}
/// Build an OpenAPI neutral v2 comparison; input hashes come from exact parsed bytes.
///
/// Propagates duplicate entity IDs from the surface comparison instead of panicking.
#[cfg(feature = "openapi")]
pub fn openapi(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
) -> anyhow::Result<JsonDiff> {
    openapi_with(
        old,
        new,
        deltas,
        old_sha,
        new_sha,
        crate::diff::EndpointMatching::Exact,
    )
}

/// [`openapi`] with explicit operation matching; `Moves` pairs operations
/// moved across a path change (see [`super::openapi::diff_with`]).
#[cfg(feature = "openapi")]
pub fn openapi_with(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    matching: crate::diff::EndpointMatching,
) -> anyhow::Result<JsonDiff> {
    openapi_with_extensions(old, new, deltas, old_sha, new_sha, matching, &[])
}

/// [`openapi_with`] with opt-in `x-*` vendor-extension metadata attached to
/// operation [`super::Entity`] and [`super::Change`] records.
#[cfg(feature = "openapi")]
pub fn openapi_with_extensions(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    matching: crate::diff::EndpointMatching,
    include_extensions: &[String],
) -> anyhow::Result<JsonDiff> {
    let resolver = crate::resolve::PairResolver::for_docs(old, new);
    openapi_from(
        old,
        new,
        deltas,
        old_sha,
        new_sha,
        &crate::diff::diff_with_resolver(old, new, matching, &resolver),
        &resolver,
        include_extensions,
    )
}

/// [`openapi_with`] over an endpoint diff the caller already computed for the
/// same specs (and also renders), so operation moves are paired once.
#[cfg(feature = "openapi")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn openapi_from(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    legacy: &crate::diff::SpecDiff,
    resolver: &crate::resolve::PairResolver,
    include_extensions: &[String],
) -> anyhow::Result<JsonDiff> {
    // Deltas do not depend on the changes; convert them without re-diffing.
    let empty = crate::diff::SpecDiff {
        old_title: legacy.old_title.clone(),
        old_version: legacy.old_version.clone(),
        new_title: legacy.new_title.clone(),
        new_version: legacy.new_version.clone(),
        changes: Vec::new(),
        unparsed_definitions: Vec::new(),
    };
    let legacy_json = crate::diff::json::to_json(&empty, deltas, old_sha, new_sha);
    let (changes, old_surface, new_surface) = super::openapi::diff_from_surfaces_with_extensions(
        old,
        new,
        legacy,
        resolver,
        include_extensions,
    )?;
    let mut document = to_json(
        old_surface,
        new_surface,
        changes,
        old_sha,
        new_sha,
        legacy_json.deltas,
    );
    document.warnings = legacy
        .unparsed_definitions
        .iter()
        .map(|entry| JsonWarning {
            code: "unparsed_definition".into(),
            spec: if entry.old { "old" } else { "new" }.into(),
            pointer: entry.pointer(),
            message: entry.to_string(),
        })
        .collect();
    Ok(document)
}

/// Build a v2 envelope for any adapter-created surfaces and classified facts.
/// Operation counts follow subject ancestry; named-type facts remain independent.
pub fn to_json(
    old: Contract,
    new: Contract,
    changes: Vec<Change>,
    old_sha: &str,
    new_sha: &str,
    deltas: Option<JsonDeltas>,
) -> JsonDiff {
    let entities: std::collections::HashMap<_, _> = old
        .entities
        .iter()
        .chain(&new.entities)
        .map(|e| (e.id.as_str(), e))
        .collect();
    // Preserve membership against every old entity ID while avoiding a full
    // old-surface scan for each new operation.
    let old_ids: std::collections::HashSet<_> =
        old.entities.iter().map(|e| e.id.as_str()).collect();
    let surviving: BTreeSet<_> = new
        .entities
        .iter()
        .filter(|e| e.kind == super::EntityKind::Operation && old_ids.contains(e.id.as_str()))
        .map(|e| e.id.as_str())
        // A moved operation survives under its new coordinate.
        .chain(
            changes
                .iter()
                .filter(|c| c.kind == super::ChangeKind::OperationMoved)
                .map(|c| c.subject.as_str()),
        )
        .collect();
    // The surviving operation containing `id`, if any.
    fn operation_of<'e>(
        entities: &std::collections::HashMap<&'e str, &'e super::Entity>,
        surviving: &BTreeSet<&str>,
        mut id: &'e str,
    ) -> Option<&'e str> {
        let mut visited = BTreeSet::new();
        while visited.insert(id) {
            let entity = entities.get(id)?;
            if entity.kind == super::EntityKind::Operation {
                return surviving.contains(id).then_some(id);
            }
            id = entity.parent.as_deref()?;
        }
        None
    }
    // A fact about a shared type changes every operation that uses it.
    let operations_changed = changes
        .iter()
        .filter(|change| {
            !matches!(
                change.kind,
                super::ChangeKind::OperationAdded | super::ChangeKind::OperationRemoved
            )
        })
        .flat_map(|change| std::iter::once(&change.subject).chain(&change.uses))
        .filter_map(|id| operation_of(&entities, &surviving, id))
        .collect::<BTreeSet<_>>()
        .len();
    let summary = Summary {
        operations_added: changes
            .iter()
            .filter(|c| c.kind == super::ChangeKind::OperationAdded)
            .count(),
        operations_removed: changes
            .iter()
            .filter(|c| c.kind == super::ChangeKind::OperationRemoved)
            .count(),
        operations_changed,
        breaking: changes
            .iter()
            .filter(|c| c.severity == Severity::Breaking)
            .count(),
        non_breaking: changes
            .iter()
            .filter(|c| c.severity == Severity::NonBreaking)
            .count(),
        review: changes
            .iter()
            .filter(|c| c.severity == Severity::Review)
            .count(),
    };
    JsonDiff {
        schema_version: 2,
        generator: JsonGenerator {
            name: "vimanam".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        old: Side {
            file_sha256: old_sha.into(),
            contract: old,
        },
        new: Side {
            file_sha256: new_sha.into(),
            contract: new,
        },
        summary,
        changes,
        deltas,
        warnings: Vec::new(),
    }
}
