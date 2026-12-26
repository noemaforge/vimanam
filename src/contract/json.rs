//! JSON v2 envelope around neutral surfaces and facts.
use super::{Change, Contract, Severity};
#[cfg(feature = "openapi")]
use crate::diff::Deltas;
use crate::diff::json::{AcceptedSummary, JsonDeltas, JsonGenerator};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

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
    /// Accepted facts by severity; totals above still include them. Omitted
    /// when all three are zero.
    #[serde(default, skip_serializing_if = "AcceptedSummary::is_zero")]
    pub accepted: AcceptedSummary,
}

impl Summary {
    /// Whether any breaking fact remains unaccepted.
    pub fn has_breaking(&self) -> bool {
        self.breaking > self.accepted.breaking
    }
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
    /// `definitions` entry that is not a valid schema (#188) or a duplicate
    /// GraphQL member. Omitted when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<JsonWarning>,
}

/// One problem with an input that the comparison worked around.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonWarning {
    /// What kind of problem: `unparsed_definition` (a `definitions` entry
    /// that is not a valid schema), `duplicate_graphql_member` (an identical
    /// duplicate GraphQL member dropped with a warning),
    /// `unresolved_security_scheme` (a security scheme whose `$ref` cannot be
    /// followed, in a requirement that was compared), or `accept_expired`,
    /// `accept_stale`, `accept_scope_mismatch` (an accept-file entry that did
    /// not apply).
    pub code: String,
    /// `old` or `new` in a diff envelope, `input` in a standalone surface, or
    /// `accept` for accept-file warnings.
    pub spec: String,
    /// Where in that spec: a JSON pointer for OpenAPI
    /// (`/definitions/<name>`), or, for GraphQL duplicate-member warnings, the
    /// warning's owner-member coordinate (`Query.x`, `Query.user.arg`,
    /// `@tag.name`, `@tag.FIELD`) — not a canonical GraphQL schema coordinate.
    /// For `spec: "accept"` it is the accept entry ID (`vc1_`/`vc2_`...), not a
    /// pointer or coordinate.
    pub pointer: String,
    /// A readable description.
    pub message: String,
}

impl JsonWarning {
    /// The stderr line for this warning: the legacy `vimanam: warning: ` prefix
    /// for OpenAPI warnings, and the plain `vimanam: ` prefix for GraphQL
    /// warnings (whose `message` is the conversion warning text, after `old: `
    /// or `new: ` in a diff).
    #[cfg(feature = "cli")]
    pub(crate) fn stderr_line(&self) -> String {
        match self.code.as_str() {
            "duplicate_graphql_member" => format!("vimanam: {}", self.message),
            _ => format!("vimanam: warning: {}", self.message),
        }
    }
}

/// Standalone single-spec Contract v2 envelope (`vimanam surface`).
///
/// Top-level key order is `schema_version`, `generator`, `file_sha256`,
/// `contract`, then `warnings` (omitted when empty).
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonSurface {
    /// Always 2.
    pub schema_version: u8,
    /// Generator identity.
    pub generator: JsonGenerator,
    /// Raw input SHA-256.
    pub file_sha256: String,
    /// Adapted contract.
    pub contract: Contract,
    /// Problems with the input that adaptation worked around. Omitted when
    /// there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<JsonWarning>,
}

impl JsonSurface {
    /// Build a standalone envelope with schema version 2 and the current
    /// generator identity.
    pub fn new(
        contract: Contract,
        file_sha256: impl Into<String>,
        warnings: Vec<JsonWarning>,
    ) -> Self {
        Self {
            schema_version: 2,
            generator: JsonGenerator {
                name: "vimanam".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            file_sha256: file_sha256.into(),
            contract,
            warnings,
        }
    }
}

/// Rejects duplicate entity IDs in an adapted surface, across every entity
/// kind (stricter than the OpenAPI diff validator, which checks services,
/// operations and arguments).
#[cfg_attr(not(feature = "cli"), allow(dead_code))]
pub(crate) fn validate_unique_entity_ids(contract: &Contract) -> anyhow::Result<()> {
    let mut seen = HashSet::with_capacity(contract.entities.len());
    for entity in &contract.entities {
        if !seen.insert(entity.id.as_str()) {
            anyhow::bail!("Duplicate contract entity ID: {}", entity.id);
        }
    }
    Ok(())
}
impl JsonDiff {
    /// Whether any breaking fact remains unaccepted.
    pub fn has_breaking(&self) -> bool {
        self.summary.has_breaking()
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
    /// Whether any breaking fact remains unaccepted.
    pub fn has_breaking(&self) -> bool {
        self.summary.has_breaking()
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
    openapi_with_options(
        old,
        new,
        deltas,
        old_sha,
        new_sha,
        matching,
        include_extensions,
        super::DiffOptions::default(),
    )
}

/// [`openapi_with_extensions`] with opt-in comparison facts (`DiffOptions`).
#[cfg(feature = "openapi")]
#[allow(clippy::too_many_arguments)]
pub fn openapi_with_options(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    matching: crate::diff::EndpointMatching,
    include_extensions: &[String],
    options: super::DiffOptions,
) -> anyhow::Result<JsonDiff> {
    let resolver = crate::resolve::PairResolver::for_docs(old, new);
    let (legacy, reach) = crate::diff::diff_with_component_reach(
        old,
        new,
        matching,
        &resolver,
        options.report_descriptions,
    );
    openapi_from(
        old,
        new,
        deltas,
        old_sha,
        new_sha,
        &legacy,
        &resolver,
        include_extensions,
        reach.as_ref(),
    )
}

#[cfg(feature = "openapi")]
fn spec_warnings(legacy: &crate::diff::SpecDiff) -> Vec<JsonWarning> {
    let side = |old: bool| if old { "old" } else { "new" }.to_string();
    let unparsed = legacy.unparsed_definitions.iter().map(|entry| JsonWarning {
        code: "unparsed_definition".into(),
        spec: side(entry.old),
        pointer: entry.pointer(),
        message: entry.to_string(),
    });
    let unresolved = legacy
        .unresolved_security_schemes
        .iter()
        .map(|entry| JsonWarning {
            code: "unresolved_security_scheme".into(),
            spec: side(entry.old),
            pointer: entry.pointer.clone(),
            message: entry.to_string(),
        });
    unparsed.chain(unresolved).collect()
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
    reach: Option<&crate::diff::ComponentReach>,
) -> anyhow::Result<JsonDiff> {
    let (changes, old_surface, new_surface) = super::openapi::diff_from_surfaces_with_extensions(
        old,
        new,
        legacy,
        resolver,
        include_extensions,
        reach,
    )?;
    let mut document = to_json(
        old_surface,
        new_surface,
        changes,
        old_sha,
        new_sha,
        crate::diff::json::json_deltas(deltas),
    );
    document.warnings = spec_warnings(legacy);
    Ok(document)
}

/// Surface-free variant of [`openapi_from`] (`diff --format markdown` and
/// `diff --format json --omit-surfaces`), never constructing full contract
/// surfaces while producing identical summary, changes, warnings, and errors.
#[cfg(all(feature = "openapi", any(feature = "cli", test)))]
#[allow(clippy::too_many_arguments, dead_code)]
pub(crate) fn openapi_from_without_surfaces(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    legacy: &crate::diff::SpecDiff,
    resolver: &crate::resolve::PairResolver,
    include_extensions: &[String],
    reach: Option<&crate::diff::ComponentReach>,
) -> anyhow::Result<JsonDiffWithoutSurfaces> {
    let (document, _) = openapi_from_without_surfaces_with_legacy_map(
        old,
        new,
        deltas,
        old_sha,
        new_sha,
        legacy,
        resolver,
        include_extensions,
        reach,
    )?;
    Ok(document)
}

/// [`openapi_from_without_surfaces`], also returning the legacy row → v2 fact
/// index map for the default OpenAPI Markdown legacy gate.
#[cfg(all(feature = "openapi", any(feature = "cli", test)))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn openapi_from_without_surfaces_with_legacy_map(
    old: &crate::ApiDocumentation,
    new: &crate::ApiDocumentation,
    deltas: Option<&Deltas>,
    old_sha: &str,
    new_sha: &str,
    legacy: &crate::diff::SpecDiff,
    resolver: &crate::resolve::PairResolver,
    include_extensions: &[String],
    reach: Option<&crate::diff::ComponentReach>,
) -> anyhow::Result<(JsonDiffWithoutSurfaces, super::openapi::LegacyFactMap)> {
    let (changes, summary, legacy_fact_map) =
        super::openapi::diff_from_without_surfaces_with_extensions_with_legacy_map(
            old,
            new,
            legacy,
            resolver,
            include_extensions,
            reach,
        )?;
    Ok((
        JsonDiffWithoutSurfaces {
            schema_version: 2,
            generator: JsonGenerator {
                name: "vimanam".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            surfaces_omitted: true,
            old: SideDigest {
                file_sha256: old_sha.into(),
            },
            new: SideDigest {
                file_sha256: new_sha.into(),
            },
            summary,
            changes,
            deltas: crate::diff::json::json_deltas(deltas),
            warnings: spec_warnings(legacy),
        },
        legacy_fact_map,
    ))
}

/// Count neutral summary fields over a change subset using the pair surfaces.
/// This is the same computation as [`to_json`] uses for its summary.
pub(crate) fn summarize_changes<'a>(
    old: &Contract,
    new: &Contract,
    changes: impl IntoIterator<Item = &'a Change>,
) -> Summary {
    let changes: Vec<&Change> = changes.into_iter().collect();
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
    Summary {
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
        accepted: AcceptedSummary::default(),
    }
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
    let summary = summarize_changes(&old, &new, changes.iter());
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

#[cfg(all(test, feature = "openapi"))]
mod tests {
    use super::*;
    use crate::diff::EndpointMatching;
    use serde_json::{Value, json};

    fn parse(value: &Value) -> crate::ApiDocumentation {
        crate::parse_openapi_bytes(&serde_json::to_vec(value).unwrap(), "json", None).unwrap()
    }

    fn openapi_without_surfaces_with_extensions(
        old: &crate::ApiDocumentation,
        new: &crate::ApiDocumentation,
        deltas: Option<&Deltas>,
        old_sha: &str,
        new_sha: &str,
        matching: EndpointMatching,
        include_extensions: &[String],
    ) -> anyhow::Result<JsonDiffWithoutSurfaces> {
        let resolver = crate::resolve::PairResolver::for_docs(old, new);
        openapi_from_without_surfaces(
            old,
            new,
            deltas,
            old_sha,
            new_sha,
            &crate::diff::diff_with_resolver(old, new, matching, &resolver),
            &resolver,
            include_extensions,
            None,
        )
    }

    fn assert_without_surfaces_parity(
        label: &str,
        old: &crate::ApiDocumentation,
        new: &crate::ApiDocumentation,
        matching: EndpointMatching,
        include_extensions: &[String],
    ) {
        let full = openapi_with_extensions(
            old,
            new,
            None,
            "oldsha",
            "newsha",
            matching,
            include_extensions,
        )
        .expect(label);
        let fast = openapi_without_surfaces_with_extensions(
            old,
            new,
            None,
            "oldsha",
            "newsha",
            matching,
            include_extensions,
        )
        .expect(label);
        assert_eq!(
            serde_json::to_vec_pretty(&fast).unwrap(),
            serde_json::to_vec_pretty(&full.without_surfaces()).unwrap(),
            "{label}: surface-free v2 JSON drifted from full.without_surfaces()"
        );
    }

    #[test]
    fn openapi_without_surfaces_matches_full_json_across_edge_cases() {
        // 1. Recursive schemas, shared & retargeted refs, Role::Value unstable refs,
        //    moved operations with removals/additions/extensions, service changes,
        //    multi-media bodies/responses, named-type direction, and pagination with `$ref` items.
        let old_rich = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "Rich", "version": "1"},
            "tags": [{"name": "Alpha"}, {"name": "Retired"}],
            "paths": {
                "/v1/items": {
                    "post": {
                        "operationId": "createItem",
                        "tags": ["Alpha"],
                        "x-owner": "team-a",
                        "x-tier": 1,
                        "parameters": [
                            {"name": "removed_q", "in": "query", "schema": {"type": "string"}},
                            {"name": "cursor", "in": "query", "schema": {"type": "string"}}
                        ],
                        "requestBody": {
                            "content": {
                                "Application/JSON": {"schema": {"$ref": "#/components/schemas/Node"}},
                                "application/xml": {"schema": {"type": "object", "properties": {"x": {"type": "string", "deprecated": false}}}}
                            }
                        },
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"$ref": "#/components/schemas/Page"}},
                                    "application/xml": {"schema": {"type": "object", "properties": {"y": {"type": "string", "deprecated": false}}}}
                                }
                            },
                            "418": {"description": "gone"}
                        }
                    }
                },
                "/retarget": {
                    "get": {
                        "tags": ["Retired"],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}
                                }
                            }
                        }
                    }
                },
                "/negated": {
                    "get": {
                        "tags": ["Alpha"],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"not": {"$ref": "#/components/schemas/Node"}}}
                                }
                            }
                        }
                    }
                }
            },
            "components": {
                "schemas": {
                    "Node": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string"},
                            "status": {"type": "string", "enum": ["active", "archived"]},
                            "next": {"$ref": "#/components/schemas/Node"}
                        },
                        "default": {"$ref": "#/components/schemas/Meta"}
                    },
                    "Meta": {"type": "object", "properties": {"flag": {"type": "string"}}},
                    "Page": {
                        "type": "object",
                        "properties": {
                            "data": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}},
                            "next_cursor": {"type": "string"}
                        }
                    },
                    "Wrap": {
                        "type": "object",
                        "properties": {"inner": {"$ref": "#/components/schemas/TargetA"}}
                    },
                    "TargetA": {"type": "object", "properties": {"f": {"type": "string"}}},
                    "TargetB": {"type": "object", "properties": {"f": {"type": "string", "deprecated": true}}},
                    "Unused": {"type": "object", "properties": {"u": {"type": "string"}}}
                }
            }
        }));
        let new_rich = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "Rich", "version": "2"},
            "tags": [{"name": "Alpha"}, {"name": "Beta"}],
            "paths": {
                "/v2/items": {
                    "post": {
                        "operationId": "createItem",
                        "tags": ["Beta"],
                        "x-owner": "team-b",
                        "x-tier": 2,
                        "parameters": [
                            {"name": "added_q", "in": "query", "schema": {"type": "integer"}},
                            {"name": "cursor", "in": "query", "schema": {"type": "string"}}
                        ],
                        "requestBody": {
                            "content": {
                                "application/json": {"schema": {"$ref": "#/components/schemas/Node"}},
                                "application/xml": {"schema": {"type": "object", "properties": {"x": {"type": "string", "deprecated": true}}}},
                                "text/plain": {"schema": {"type": "string"}}
                            }
                        },
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"$ref": "#/components/schemas/Page"}},
                                    "application/xml": {"schema": {"type": "object", "properties": {"y": {"type": "string", "deprecated": true}}}}
                                }
                            },
                            "201": {"description": "created"}
                        }
                    }
                },
                "/retarget": {
                    "get": {
                        "tags": ["Alpha", "Beta"],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"$ref": "#/components/schemas/Wrap"}}
                                }
                            }
                        }
                    }
                },
                "/negated": {
                    "get": {
                        "tags": ["Alpha"],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {"schema": {"not": {"$ref": "#/components/schemas/Node"}}}
                                }
                            }
                        }
                    }
                }
            },
            "components": {
                "schemas": {
                    "Node": {
                        "type": "object",
                        "properties": {
                            "id": {"type": "string"},
                            "status": {"type": "string", "enum": ["active"]},
                            "added": {"type": "boolean"},
                            "next": {"$ref": "#/components/schemas/Node"}
                        },
                        "default": {"$ref": "#/components/schemas/Meta"}
                    },
                    "Meta": {"type": "object", "properties": {"flag": {"type": "integer", "deprecated": true}}},
                    "Page": {
                        "type": "object",
                        "properties": {
                            "data": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}},
                            "next_cursor": {"type": "string"},
                            "has_more": {"type": "boolean"}
                        }
                    },
                    "Wrap": {
                        "type": "object",
                        "properties": {"inner": {"$ref": "#/components/schemas/TargetB"}}
                    },
                    "TargetA": {"type": "object", "properties": {"f": {"type": "string"}}},
                    "TargetB": {"type": "object", "properties": {"f": {"type": "string", "deprecated": true}}},
                    "Unused": {"type": "object", "properties": {"u": {"type": "integer"}}},
                    "BrandNew": {"type": "string"}
                }
            }
        }));

        let ext = vec!["x-owner".to_string(), "x-tier".to_string()];
        assert_without_surfaces_parity(
            "rich exact",
            &old_rich,
            &new_rich,
            EndpointMatching::Exact,
            &[],
        );
        assert_without_surfaces_parity(
            "rich moves",
            &old_rich,
            &new_rich,
            EndpointMatching::Moves,
            &[],
        );
        assert_without_surfaces_parity(
            "rich moves + ext",
            &old_rich,
            &new_rich,
            EndpointMatching::Moves,
            &ext,
        );

        // 2. OAS2 schema-less parameter defaults, all 8 constraints, inline deprecation,
        //    and unparsed `definitions` warnings.
        let old_oas2 = parse(&json!({
            "swagger": "2.0",
            "info": {"title": "OAS2", "version": "1"},
            "paths": {
                "/items": {
                    "get": {
                        "parameters": [
                            {
                                "name": "q",
                                "in": "query",
                                "type": "string",
                                "default": "a",
                                "minLength": 1,
                                "maxLength": 10,
                                "pattern": "^[a-z]+$",
                                "deprecated": false
                            },
                            {
                                "name": "n",
                                "in": "query",
                                "type": "integer",
                                "minimum": 1,
                                "maximum": 100,
                                "multipleOf": 5
                            },
                            {
                                "name": "tags",
                                "in": "query",
                                "type": "array",
                                "items": {"type": "string"},
                                "minItems": 1,
                                "maxItems": 5
                            }
                        ],
                        "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Bad"}}}
                    }
                }
            },
            "definitions": {"Bad": 42}
        }));
        let new_oas2 = parse(&json!({
            "swagger": "2.0",
            "info": {"title": "OAS2", "version": "2"},
            "paths": {
                "/items": {
                    "get": {
                        "parameters": [
                            {
                                "name": "q",
                                "in": "query",
                                "type": "string",
                                "default": "b",
                                "minLength": 2,
                                "maxLength": 20,
                                "pattern": "^[a-z0-9]+$",
                                "deprecated": true
                            },
                            {
                                "name": "n",
                                "in": "query",
                                "type": "integer",
                                "minimum": 2,
                                "maximum": 50,
                                "multipleOf": 10
                            },
                            {
                                "name": "tags",
                                "in": "query",
                                "type": "array",
                                "items": {"type": "string"},
                                "minItems": 2,
                                "maxItems": 10
                            }
                        ],
                        "responses": {"200": {"description": "ok", "schema": {"$ref": "#/definitions/Bad"}}}
                    }
                }
            },
            "definitions": {"Bad": 99}
        }));
        assert_without_surfaces_parity(
            "oas2 + unparsed",
            &old_oas2,
            &new_oas2,
            EndpointMatching::Moves,
            &[],
        );

        // 3. Empty legacy diff with non-empty v2 diff (unused type edit, inline
        //    deprecation, service membership change, pagination change).
        let old_v2_only = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "V2Only", "version": "1"},
            "tags": [{"name": "A"}, {"name": "B"}],
            "paths": {
                "/list": {
                    "get": {
                        "tags": ["A"],
                        "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {
                                        "schema": {
                                            "type": "object",
                                            "properties": {
                                                "items": {"type": "array", "items": {"type": "string"}},
                                                "next_cursor": {"type": "string", "deprecated": false}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
            "components": {
                "schemas": {
                    "Unused": {"type": "object", "properties": {"k": {"type": "string"}}}
                }
            }
        }));
        let new_v2_only = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "V2Only", "version": "1"},
            "tags": [{"name": "A"}, {"name": "B"}],
            "paths": {
                "/list": {
                    "get": {
                        "tags": ["B"],
                        "parameters": [{"name": "cursor", "in": "query", "schema": {"type": "string"}}],
                        "responses": {
                            "200": {
                                "description": "ok",
                                "content": {
                                    "application/json": {
                                        "schema": {
                                            "type": "object",
                                            "properties": {
                                                "items": {"type": "array", "items": {"type": "string"}},
                                                "next_cursor": {"type": "string", "deprecated": true}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            },
            "components": {
                "schemas": {
                    "Unused": {"type": "object", "properties": {"k": {"type": "integer"}}}
                }
            }
        }));
        assert!(
            crate::diff::diff(&old_v2_only, &new_v2_only)
                .changes
                .is_empty()
        );
        let fast_v2_only = openapi_without_surfaces_with_extensions(
            &old_v2_only,
            &new_v2_only,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
        )
        .unwrap();
        assert!(!fast_v2_only.changes.is_empty());
        assert_without_surfaces_parity(
            "empty legacy / non-empty v2",
            &old_v2_only,
            &new_v2_only,
            EndpointMatching::Moves,
            &[],
        );
    }

    #[test]
    fn openapi_without_surfaces_rejects_duplicate_entity_ids_identically() {
        let base = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "Test", "version": "1"},
            "paths": {"/widgets": {"get": {"operationId": "list", "parameters": [], "responses": {"200": {"description": "ok"}}}}}
        }));

        // Duplicate Service
        let mut dup_service = base.clone();
        dup_service.services.push(dup_service.services[0].clone());
        let full_err = openapi(&base, &dup_service, None, "a", "b")
            .unwrap_err()
            .to_string();
        let fast_err = openapi_without_surfaces_with_extensions(
            &base,
            &dup_service,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
        )
        .unwrap_err()
        .to_string();
        assert!(
            full_err.starts_with("Duplicate contract entity ID: ve2_"),
            "{full_err}"
        );
        assert_eq!(fast_err, full_err);

        // Duplicate Operation (case-folded method)
        let mut dup_op = base.clone();
        let mut second_op = dup_op.endpoints[0].clone();
        second_op.method = second_op.method.to_lowercase();
        dup_op.endpoints.push(second_op);
        let full_err = openapi(&dup_op, &base, None, "a", "b")
            .unwrap_err()
            .to_string();
        let fast_err = openapi_without_surfaces_with_extensions(
            &dup_op,
            &base,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
        )
        .unwrap_err()
        .to_string();
        assert!(
            full_err.starts_with("Duplicate contract entity ID: ve2_"),
            "{full_err}"
        );
        assert_eq!(fast_err, full_err);

        // Duplicate Argument within an endpoint
        let mut with_param = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "P", "version": "1"},
            "paths": {"/x": {"get": {
                "parameters": [{"name": "id", "in": "query", "schema": {"type": "string"}}],
                "responses": {"200": {"description": "ok"}}
            }}}
        }));
        let dup_p = with_param.endpoints[0].parameters[0].clone();
        with_param.endpoints[0].parameters.push(dup_p);
        let full_err = openapi(&base, &with_param, None, "a", "b")
            .unwrap_err()
            .to_string();
        let fast_err = openapi_without_surfaces_with_extensions(
            &base,
            &with_param,
            None,
            "a",
            "b",
            EndpointMatching::Exact,
            &[],
        )
        .unwrap_err()
        .to_string();
        assert!(
            full_err.starts_with("Duplicate contract entity ID: ve2_"),
            "{full_err}"
        );
        assert_eq!(fast_err, full_err);
    }

    #[test]
    fn validate_unique_entity_ids_rejects_duplicate_service_operation_argument_ids() {
        let base = parse(&json!({
            "openapi": "3.0.3",
            "info": {"title": "Test", "version": "1"},
            "paths": {"/widgets": {"get": {"operationId": "list", "parameters": [], "responses": {"200": {"description": "ok"}}}}}
        }));
        let duplicate_contracts = {
            let mut dup_service = base.clone();
            dup_service.services.push(dup_service.services[0].clone());
            let mut dup_op = base.clone();
            let mut second_op = dup_op.endpoints[0].clone();
            second_op.method = second_op.method.to_lowercase();
            dup_op.endpoints.push(second_op);
            let mut with_param = parse(&json!({
                "openapi": "3.0.3",
                "info": {"title": "P", "version": "1"},
                "paths": {"/x": {"get": {
                    "parameters": [{"name": "id", "in": "query", "schema": {"type": "string"}}],
                    "responses": {"200": {"description": "ok"}}
                }}}
            }));
            let dup_p = with_param.endpoints[0].parameters[0].clone();
            with_param.endpoints[0].parameters.push(dup_p);
            [dup_service, dup_op, with_param]
        };
        for doc in duplicate_contracts {
            let contract = crate::contract::openapi::adapt(&doc);
            let err = validate_unique_entity_ids(&contract)
                .unwrap_err()
                .to_string();
            assert!(
                err.starts_with("Duplicate contract entity ID: ve2_"),
                "{err}"
            );
        }
    }
}

#[cfg(test)]
mod surface_tests {
    use super::*;
    use serde_json::json;

    fn minimal_contract() -> Contract {
        Contract {
            format: super::super::Format::Openapi,
            title: "T".into(),
            version: "1".into(),
            entities: Vec::new(),
        }
    }

    #[test]
    fn json_surface_new_serializes_key_order_and_roundtrips() {
        let surface = JsonSurface::new(minimal_contract(), "abc123", Vec::new());
        assert_eq!(surface.schema_version, 2);
        assert_eq!(surface.generator.name, "vimanam");
        assert_eq!(surface.generator.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(surface.file_sha256, "abc123");
        let value = serde_json::to_value(&surface).unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            ["schema_version", "generator", "file_sha256", "contract"]
        );
        let parsed: JsonSurface = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), value);

        let warning = JsonWarning {
            code: "unparsed_definition".into(),
            spec: "input".into(),
            pointer: "/definitions/Bad".into(),
            message: "message".into(),
        };
        let surface = JsonSurface::new(minimal_contract(), "abc123", vec![warning.clone()]);
        let value = serde_json::to_value(&surface).unwrap();
        let keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            keys,
            [
                "schema_version",
                "generator",
                "file_sha256",
                "contract",
                "warnings"
            ]
        );
        let warning_value = &value["warnings"][0];
        let warning_keys: Vec<_> = warning_value.as_object().unwrap().keys().cloned().collect();
        assert_eq!(warning_keys, ["code", "spec", "pointer", "message"]);
        let parsed: JsonSurface = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.warnings, vec![warning]);
    }

    #[test]
    fn validate_unique_entity_ids_rejects_any_duplicate_kind() {
        let mut contract = minimal_contract();
        let entity = |id: &str, kind: super::super::EntityKind| super::super::Entity {
            id: id.into(),
            kind,
            name: "n".into(),
            parent: None,
            services: vec![],
            native: super::super::NativeLocation::Openapi {
                method: None,
                path: None,
                parameter_in: None,
                status: None,
                pointer: "/x".into(),
                resolved: false,
            },
            attributes: json!({}),
            references: vec![],
            extensions: Default::default(),
        };
        contract
            .entities
            .push(entity("ve2_dup", super::super::EntityKind::Service));
        validate_unique_entity_ids(&contract).unwrap();
        contract
            .entities
            .push(entity("ve2_dup", super::super::EntityKind::Value));
        let err = validate_unique_entity_ids(&contract)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "Duplicate contract entity ID: ve2_dup");
    }
}
