//! Format-neutral contract surfaces and adapter-classified change records.
//!
//! OpenAPI is the first adapter. GraphQL and protobuf native locations are
//! representable without making HTTP concepts part of neutral identity.

#[cfg(feature = "graphql")]
pub mod graphql;
pub mod json;
#[cfg(feature = "openapi")]
pub mod openapi;
#[cfg(feature = "protobuf")]
pub mod protobuf;
#[cfg(feature = "openapi")]
use crate::diff::json::canonical_json;
use crate::diff::json::{CanonicalField, canonical_object_sha256_hex};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

/// Source contract language (not its document version).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Format {
    /// OpenAPI or Swagger.
    Openapi,
    /// GraphQL SDL or introspection.
    Graphql,
    /// Protocol Buffers or descriptors.
    Protobuf,
}

impl Format {
    /// Stable snake_case name matching serde serialization.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            Format::Openapi => "openapi",
            Format::Graphql => "graphql",
            Format::Protobuf => "protobuf",
        }
    }
}

/// A native coordinate. Pointers in OpenAPI address normalized schemas when
/// `resolved` is true; they must not be interpreted as input-file pointers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "format", rename_all = "snake_case")]
pub enum NativeLocation {
    /// OpenAPI HTTP or reusable-schema coordinate.
    Openapi {
        /// HTTP method, when operation-scoped.
        method: Option<String>,
        /// Exact template without basePath.
        path: Option<String>,
        /// Parameter location, when applicable.
        parameter_in: Option<String>,
        /// Response status, when applicable.
        status: Option<String>,
        /// Normalized schema or surface coordinate.
        pointer: String,
        /// Whether refs were expanded.
        resolved: bool,
    },
    /// GraphQL schema coordinate, including `Type.field(arg:)`, `@directive`,
    /// and `@directive(arg:)`.
    Graphql {
        /// Schema coordinate.
        coordinate: String,
    },
    /// Protobuf symbol and optional wire identity.
    Protobuf {
        /// Fully qualified symbol.
        full_name: String,
        /// Field or enum number, if applicable.
        number: Option<i32>,
    },
}

/// Role of a contract entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntityKind {
    /// Service or GraphQL root.
    Service,
    /// HTTP operation, root field or RPC.
    Operation,
    /// Named type.
    Type,
    /// Object/input/message field.
    Field,
    /// Operation/field input argument.
    Argument,
    /// Result variant (HTTP status, RPC output).
    Result,
    /// Enum value.
    Value,
}

impl EntityKind {
    /// Stable snake_case name matching serde serialization.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            EntityKind::Service => "service",
            EntityKind::Operation => "operation",
            EntityKind::Type => "type",
            EntityKind::Field => "field",
            EntityKind::Argument => "argument",
            EntityKind::Result => "result",
            EntityKind::Value => "value",
        }
    }
}

/// A node in the neutral contract surface. Parent links form a forest;
/// references represent shared types and recursive edges without expansion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    /// Stable identity, independent of annotations and document order.
    pub id: String,
    /// Entity category.
    pub kind: EntityKind,
    /// Native display name.
    pub name: String,
    /// Containing entity, absent for roots.
    pub parent: Option<String>,
    /// Service memberships; operations may have several.
    pub services: Vec<String>,
    /// Source coordinate.
    pub native: NativeLocation,
    /// Contract-language-specific attributes, including schema constraints.
    pub attributes: Value,
    /// Referenced named type IDs (including cyclic references).
    pub references: Vec<String>,
    /// Opt-in vendor extensions (`diff --include-extensions`), keyed in
    /// deterministic sorted order. Excluded from [`entity_id`] and [`compare`],
    /// and omitted when empty.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub extensions: IndexMap<String, Value>,
}

/// Complete neutral surface for a single source document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Contract {
    /// Source language.
    pub format: Format,
    /// Declared API title.
    pub title: String,
    /// Declared API version.
    pub version: String,
    /// Nodes in deterministic native order.
    pub entities: Vec<Entity>,
}

/// Format-neutral change vocabulary. Native detail covers refinements that do
/// not fit these categories without inventing cross-format equivalences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ChangeKind {
    /// A service appeared.
    ServiceAdded,
    /// A service disappeared.
    ServiceRemoved,
    /// An operation appeared.
    OperationAdded,
    /// An operation disappeared.
    OperationRemoved,
    /// An operation's declared name changed.
    OperationRenamed,
    /// An operation kept its identity across a native coordinate change (an
    /// OpenAPI path move). The subject is the new coordinate; details name the
    /// old one.
    OperationMoved,
    /// A type appeared.
    TypeAdded,
    /// A type disappeared.
    TypeRemoved,
    /// A type category changed.
    TypeKindChanged,
    /// An argument appeared.
    ArgumentAdded,
    /// An argument disappeared.
    ArgumentRemoved,
    /// Requiredness changed.
    ArgumentRequiredChanged,
    /// An argument type changed.
    ArgumentTypeChanged,
    /// A field appeared.
    FieldAdded,
    /// A field disappeared.
    FieldRemoved,
    /// A field type changed.
    FieldTypeChanged,
    /// Requiredness changed.
    FieldRequiredChanged,
    /// Nullability changed.
    NullabilityChanged,
    /// An enum value appeared.
    EnumValueAdded,
    /// An enum value disappeared.
    EnumValueRemoved,
    /// Deprecation changed.
    DeprecatedChanged,
    /// What a caller has to send to be authorized changed (OpenAPI).
    SecurityChanged,
    /// A default changed.
    DefaultChanged,
    /// Pagination shape/controls changed.
    PaginationChanged,
    /// A description or comment changed (opt-in `--report-descriptions`).
    DescriptionChanged,
    /// A per-value enum description changed (opt-in `--report-descriptions`).
    EnumValueDescriptionChanged,
    /// The value of a vendor extension named by `--include-extensions` changed
    /// on an operation (opt-in).
    ExtensionChanged,
    /// Wire or transport identity changed.
    WireIdentityChanged,
    /// A result variant appeared.
    ResultAdded,
    /// A result variant disappeared.
    ResultRemoved,
    /// Another constraint changed.
    ConstraintChanged,
}

impl ChangeKind {
    /// Stable snake_case name matching serde serialization.
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            ChangeKind::ServiceAdded => "service_added",
            ChangeKind::ServiceRemoved => "service_removed",
            ChangeKind::OperationAdded => "operation_added",
            ChangeKind::OperationRemoved => "operation_removed",
            ChangeKind::OperationRenamed => "operation_renamed",
            ChangeKind::OperationMoved => "operation_moved",
            ChangeKind::TypeAdded => "type_added",
            ChangeKind::TypeRemoved => "type_removed",
            ChangeKind::TypeKindChanged => "type_kind_changed",
            ChangeKind::ArgumentAdded => "argument_added",
            ChangeKind::ArgumentRemoved => "argument_removed",
            ChangeKind::ArgumentRequiredChanged => "argument_required_changed",
            ChangeKind::ArgumentTypeChanged => "argument_type_changed",
            ChangeKind::FieldAdded => "field_added",
            ChangeKind::FieldRemoved => "field_removed",
            ChangeKind::FieldTypeChanged => "field_type_changed",
            ChangeKind::FieldRequiredChanged => "field_required_changed",
            ChangeKind::NullabilityChanged => "nullability_changed",
            ChangeKind::EnumValueAdded => "enum_value_added",
            ChangeKind::EnumValueRemoved => "enum_value_removed",
            ChangeKind::DeprecatedChanged => "deprecated_changed",
            ChangeKind::SecurityChanged => "security_changed",
            ChangeKind::DefaultChanged => "default_changed",
            ChangeKind::PaginationChanged => "pagination_changed",
            ChangeKind::DescriptionChanged => "description_changed",
            ChangeKind::EnumValueDescriptionChanged => "enum_value_description_changed",
            ChangeKind::ExtensionChanged => "extension_changed",
            ChangeKind::WireIdentityChanged => "wire_identity_changed",
            ChangeKind::ResultAdded => "result_added",
            ChangeKind::ResultRemoved => "result_removed",
            ChangeKind::ConstraintChanged => "constraint_changed",
        }
    }
}

/// Adapter verdict, deliberately independent of neutral kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Severity {
    /// Existing clients can break.
    Breaking,
    /// Additive or relaxing.
    NonBreaking,
    /// Usage-dependent or inferred.
    Review,
}

/// Aggregate only already matched directional verdicts; absence is conservative.
#[cfg(any(test, feature = "openapi"))]
pub(crate) fn named_type_severity(uses: impl IntoIterator<Item = Severity>) -> Severity {
    uses.into_iter()
        .reduce(|a, b| match (a, b) {
            (Severity::Breaking, _) | (_, Severity::Breaking) => Severity::Breaking,
            (Severity::Review, _) | (_, Severity::Review) => Severity::Review,
            _ => Severity::NonBreaking,
        })
        .unwrap_or(Severity::Review)
}

/// Opt-in comparison facts that are off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Report description/comment changes as review facts
    /// (`diff --report-descriptions`).
    pub report_descriptions: bool,
}

/// Opt-in before/after operation vendor-extension metadata attached to a
/// [`Change`] (`diff --include-extensions`). Excluded from [`change_id`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeExtensions {
    /// Selected extensions on the old operation, in sorted key order.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub before: IndexMap<String, Value>,
    /// Selected extensions on the new operation, in sorted key order.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub after: IndexMap<String, Value>,
}

impl ChangeExtensions {
    /// Whether neither side carries any selected extension.
    pub fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty()
    }
}

/// The details of a [`Change`]: a JSON value that facts can share, since
/// thousands of operations can have one change in common. It reads and compares
/// like the [`Value`]; writing to it copies what is shared.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Details(Arc<Value>);

impl From<Value> for Details {
    fn from(value: Value) -> Self {
        Details(Arc::new(value))
    }
}

impl std::ops::Deref for Details {
    type Target = Value;

    fn deref(&self) -> &Value {
        &self.0
    }
}

impl std::ops::DerefMut for Details {
    fn deref_mut(&mut self) -> &mut Value {
        Arc::make_mut(&mut self.0)
    }
}

impl PartialEq<Value> for Details {
    fn eq(&self, other: &Value) -> bool {
        **self == *other
    }
}

/// One neutral fact with its adapter verdict and native explanation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Content-derived vc2 identifier.
    pub id: String,
    /// Stable ID of the changed entity or containing schema root.
    pub subject: String,
    /// Neutral fact.
    pub kind: ChangeKind,
    /// Adapter verdict.
    pub severity: Severity,
    /// Compatibility dimensions (e.g. source, wire, wire_json).
    pub impacts: Vec<String>,
    /// Native location, retaining format-specific attribution.
    pub native: NativeLocation,
    /// Adapter's native change kind.
    pub native_kind: String,
    /// Lossless adapter-specific change details; absence is explicit. Facts
    /// about operations that share a security change share them.
    pub details: Details,
    /// Context, not identity: entity IDs of the uses (OpenAPI arguments and
    /// results) that reach a changed shared type, for a fact reported once at
    /// the type rather than once per use. Excluded from the ID, so a new
    /// operation using the type does not change the fact's ID. Omitted when
    /// empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// Context, not identity: IDs (`vc2_...`) of the normal OpenAPI
    /// `component_schema_changed` facts emitted for the same edit (same
    /// component, same schema-relative pointer, compatible before/after) as this
    /// independent named-type fact. Sorted ascending and deduplicated. Excluded
    /// from the ID and omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_edit_as: Vec<String>,
    /// Opt-in operation vendor-extension metadata (`diff --include-extensions`),
    /// carrying `before` and/or `after` maps for the affected operation.
    /// Excluded from [`change_id`] and omitted when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<ChangeExtensions>,
    /// Context, not identity: this fact was accepted by an accept-file entry.
    /// Excluded from [`change_id`] and omitted when false.
    #[serde(default, skip_serializing_if = "crate::diff::json::is_false")]
    pub accepted: bool,
    /// Context, not identity: reason from the matching accept entry. Excluded
    /// from [`change_id`] and omitted when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_reason: Option<String>,
}

impl Change {
    /// Recompute the stable ID. Severity, impacts, native display details,
    /// `uses`, `same_edit_as`, `extensions`, `accepted` and `accept_reason` are
    /// excluded; subject, neutral kind and fact details are hashed.
    pub fn refresh_id(&mut self) {
        self.id = change_id(self);
    }
}

/// Re-resolvable reference to a neutral [`Entity`] for external stores,
/// suppression lists, and agent memory systems.
///
/// Storing `format` and `coordinate` alongside [`Self::id`] (`ve2_...`) allows
/// a store to re-resolve an entity if a minor or major release intentionally
/// revises identity construction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    /// Content-derived `ve2_` entity identifier.
    pub id: String,
    /// Source contract format.
    pub format: Format,
    /// Format-scoped canonical coordinate hashed into [`Self::id`].
    pub coordinate: String,
}

impl Contract {
    /// Build a re-resolvable [`Citation`] for `entity`, resolving parent roots
    /// within this surface for nested schema fields, enum values, and extensions.
    pub fn cite(&self, entity: &Entity) -> Citation {
        if !needs_parent_lookup(entity) {
            return cite(entity);
        }
        cite_with_lookup(entity, &|pid| self.entities.iter().find(|e| e.id == pid))
    }

    /// Build re-resolvable [`Citation`] records for every entity in this
    /// surface in declaration order, indexing parent links once in O(N) time.
    pub fn citations(&self) -> Vec<Citation> {
        if !self.entities.iter().any(needs_parent_lookup) {
            return self.entities.iter().map(cite).collect();
        }
        let index: std::collections::HashMap<&str, &Entity> =
            self.entities.iter().map(|e| (e.id.as_str(), e)).collect();
        self.entities
            .iter()
            .map(|entity| cite_with_lookup(entity, &|pid| index.get(pid).copied()))
            .collect()
    }
}

/// Build a re-resolvable [`Citation`] from `entity`.
///
/// Reconstructs the exact canonical coordinate hashed into [`entity_id`] for
/// standalone roots (`Service`, `Operation`, `Type`, `Argument`, `Result`, all
/// GraphQL entities, and standard Protobuf message fields). For nested OpenAPI
/// schema fields/enum values or Protobuf enum values/extensions whose root
/// coordinate lives on a parent entity, prefer [`Contract::cite`].
pub fn cite(entity: &Entity) -> Citation {
    cite_with_lookup(entity, &|_| None)
}

fn needs_parent_lookup(entity: &Entity) -> bool {
    matches!(
        (&entity.native, entity.kind),
        (
            NativeLocation::Protobuf {
                number: Some(_),
                ..
            },
            _
        ) | (
            NativeLocation::Openapi { .. },
            EntityKind::Field | EntityKind::Value
        )
    )
}

/// The canonical operation coordinate, from the identity string alone:
/// `webhooks/NAME` is a webhook, anything else is a path (OAS 3.1.1 §4.8.8
/// makes a path field name start with `/`, so the two cannot collide) (#167).
///
/// Every operation-rooted coordinate — the entity, a moved operation's root,
/// `from_operation`, each `uses` id of a component fact, and [`Contract::cite`]'s
/// re-resolution — is built here, so a webhook coordinate cannot be invented at
/// one site and missed at another.
pub(crate) fn operation_root(path: &str, method: &str) -> String {
    fn escape(s: &str) -> String {
        s.replace('~', "~0").replace('/', "~1")
    }
    match path.strip_prefix("webhooks/") {
        Some(name) => format!("/webhooks/{}/{}", escape(name), method.to_lowercase()),
        None => format!("/paths/{}/{}", escape(path), method.to_lowercase()),
    }
}

fn cite_with_lookup<'a>(
    entity: &'a Entity,
    lookup: &dyn Fn(&str) -> Option<&'a Entity>,
) -> Citation {
    let esc = |s: &str| s.replace('~', "~0").replace('/', "~1");
    let (format, coordinate) = match &entity.native {
        NativeLocation::Graphql { coordinate } => (Format::Graphql, coordinate.clone()),
        NativeLocation::Protobuf { full_name, number } => {
            let coord = match number {
                None => {
                    if entity.kind == EntityKind::Type {
                        match entity.attributes.get("kind").and_then(Value::as_str) {
                            Some("package") => format!("package\0{full_name}"),
                            Some("file") => format!("file\0{full_name}"),
                            _ => full_name.clone(),
                        }
                    } else {
                        full_name.clone()
                    }
                }
                Some(n) => {
                    let parent_fqn = entity
                        .parent
                        .as_deref()
                        .and_then(lookup)
                        .map(|p| p.name.as_str())
                        .unwrap_or_else(|| {
                            full_name
                                .rsplit_once('.')
                                .map_or(full_name.as_str(), |(p, _)| p)
                        });
                    if entity.kind == EntityKind::Value {
                        format!("{parent_fqn}#{n}:{full_name}")
                    } else {
                        format!("{parent_fqn}#{n}")
                    }
                }
            };
            (Format::Protobuf, coord)
        }
        NativeLocation::Openapi {
            method,
            path,
            parameter_in,
            status,
            pointer,
            ..
        } => {
            let op_root = || {
                operation_root(
                    path.as_deref().unwrap_or(""),
                    method.as_deref().unwrap_or(""),
                )
            };
            let coord = match entity.kind {
                EntityKind::Service | EntityKind::Type => pointer.clone(),
                EntityKind::Operation => op_root(),
                EntityKind::Argument => format!(
                    "{}/arguments/{}/{}",
                    op_root(),
                    esc(parameter_in.as_deref().unwrap_or("")),
                    esc(&entity.name)
                ),
                EntityKind::Result => format!(
                    "{}/results/{}",
                    op_root(),
                    esc(status.as_deref().unwrap_or(&entity.name))
                ),
                EntityKind::Field | EntityKind::Value => {
                    let root = (|| {
                        let mut visited: Vec<&str> = Vec::new();
                        let mut cur = entity.parent.as_deref();
                        while let Some(pid) = cur {
                            if visited.contains(&pid) {
                                break;
                            }
                            let anc = lookup(pid)?;
                            if matches!(
                                anc.kind,
                                EntityKind::Type | EntityKind::Argument | EntityKind::Result
                            ) {
                                return Some(cite(anc).coordinate);
                            }
                            visited.push(pid);
                            cur = anc.parent.as_deref();
                        }
                        None
                    })()
                    .unwrap_or_else(|| {
                        if method.is_some() && path.is_some() {
                            op_root()
                        } else {
                            String::new()
                        }
                    });
                    if entity.kind == EntityKind::Value {
                        format!("{root}{pointer}/enum/{}", entity.name)
                    } else {
                        format!("{root}{pointer}")
                    }
                }
            };
            (Format::Openapi, coord)
        }
    };
    Citation {
        id: entity.id.clone(),
        format,
        coordinate,
    }
}

/// Stable entity ID: SHA-256 of canonical {v:2, format, kind, coordinate}.
pub fn entity_id(format: Format, kind: EntityKind, coordinate: &str) -> String {
    format!(
        "ve2_{}",
        canonical_object_sha256_hex(&[
            ("coordinate", CanonicalField::Str(coordinate)),
            ("format", CanonicalField::Str(format.as_str())),
            ("kind", CanonicalField::Str(kind.as_str())),
            ("v", CanonicalField::U64(2)),
        ])
    )
}

/// Stable neutral change ID: SHA-256 of canonical {v:2, subject, kind, details}.
///
/// The canonical object is hashed as it is serialised, never built: a fact's
/// details can hold a very long pointer (#196).
pub fn change_id(change: &Change) -> String {
    format!(
        "vc2_{}",
        canonical_object_sha256_hex(&[
            ("details", CanonicalField::Value(&change.details)),
            ("kind", CanonicalField::Str(change.kind.as_str())),
            ("subject", CanonicalField::Str(&change.subject)),
            ("v", CanonicalField::U64(2)),
        ])
    )
}

/// An adapter owns compatibility classification. Neutral kinds alone cannot
/// decide directional nullability, source compatibility or wire compatibility.
pub trait Adapter {
    /// Normalize attributes before comparison; default compares all values.
    fn normalize_attributes(&self, subject: &Entity) -> Value {
        subject.attributes.clone()
    }

    /// Present the source surface value for a difference in normalized
    /// attributes. Adapters that normalize equivalent representations can
    /// preserve the original value in change details and IDs.
    fn attribute_detail_value<'a>(
        &self,
        _subject: &'a Entity,
        _pointer: &str,
        value: &'a Value,
    ) -> &'a Value {
        value
    }

    /// Refine a native location for an attribute pointer.
    fn change_location(&self, subject: &Entity, _pointer: &str) -> NativeLocation {
        subject.native.clone()
    }

    /// Map an adapter-specific attribute difference to a neutral kind.
    /// Default preserves an opaque constraint fact for custom adapters.
    fn attribute_kind(
        &self,
        _subject: &Entity,
        _pointer: &str,
        _change: &crate::diff::ValueChangeKind,
    ) -> ChangeKind {
        ChangeKind::ConstraintChanged
    }

    /// Map a structural edge or native identity difference to a neutral fact.
    /// Returning `None` ignores an adapter-specific representation detail.
    fn structural_kind(&self, _subject: &Entity, _field: &str) -> Option<ChangeKind> {
        Some(ChangeKind::ConstraintChanged)
    }

    /// Classify a fact about this subject (including input/output context).
    fn classify(
        &self,
        subject: &Entity,
        kind: ChangeKind,
        details: &Value,
    ) -> (Severity, Vec<String>);
}

/// Neutral comparison for adapter-created surfaces. Adapters can add composite
/// facts (pagination, renames) after this basic identity/attribute comparison.
/// Changed attributes retain explicit presence and are classified by the adapter.
pub fn compare(
    old: &Contract,
    new: &Contract,
    adapter: &impl Adapter,
) -> anyhow::Result<Vec<Change>> {
    anyhow::ensure!(
        old.format == new.format,
        "Cannot compare different contract formats"
    );
    let index = |contract: &Contract| -> anyhow::Result<std::collections::HashMap<String, usize>> {
        let mut map = std::collections::HashMap::with_capacity(contract.entities.len());
        for (i, entity) in contract.entities.iter().enumerate() {
            anyhow::ensure!(
                map.insert(entity.id.clone(), i).is_none(),
                "Duplicate contract entity ID: {}",
                entity.id
            );
        }
        Ok(map)
    };
    let old_index = index(old)?;
    let new_index = index(new)?;
    let mut changes = Vec::new();
    for entity in &old.entities {
        if let Some(&position) = new_index.get(&entity.id) {
            let next = &new.entities[position];
            let mut values = Vec::new();
            let (before, after) = (
                adapter.normalize_attributes(entity),
                adapter.normalize_attributes(next),
            );
            // The members of a union have no order. Nothing here says what a
            // reference stands for.
            #[cfg(feature = "openapi")]
            let (before, after) =
                if entity.kind == EntityKind::Type && old.format == Format::Openapi {
                    let docs = crate::diff::align::NoTargets::default();
                    let (before, after) =
                        crate::diff::align::align_schemas(&before, &after, (&docs, &docs));
                    (before.into_owned(), after.into_owned())
                } else {
                    (before, after)
                };
            crate::diff::diff_values(&before, &after, &mut String::new(), &mut values);
            for value in values {
                use crate::diff::ValueChangeKind as V;
                let (before, after) = match &value.kind {
                    V::Added(v) => (
                        json!({"present":false}),
                        json!({"present":true,"value":adapter.attribute_detail_value(next, &value.pointer, v)}),
                    ),
                    V::Removed(v) => (
                        json!({"present":true,"value":adapter.attribute_detail_value(entity, &value.pointer, v)}),
                        json!({"present":false}),
                    ),
                    V::Changed { old, new } => (
                        json!({"present":true,"value":adapter.attribute_detail_value(entity, &value.pointer, old)}),
                        json!({"present":true,"value":adapter.attribute_detail_value(next, &value.pointer, new)}),
                    ),
                };
                let kind = adapter.attribute_kind(entity, &value.pointer, &value.kind);
                let details = json!({"pointer":value.pointer,"before":before,"after":after});
                push(&mut changes, entity, kind, details, adapter);
            }
            for (field, before, after) in structural_values(entity, next) {
                if before != after
                    && let Some(kind) = adapter.structural_kind(entity, field)
                {
                    push(
                        &mut changes,
                        entity,
                        kind,
                        json!({"structural":field,"before":before,"after":after}),
                        adapter,
                    );
                }
            }
        } else {
            push(
                &mut changes,
                entity,
                removed(entity.kind),
                json!({}),
                adapter,
            );
        }
    }
    for entity in &new.entities {
        if !old_index.contains_key(&entity.id) {
            push(&mut changes, entity, added(entity.kind), json!({}), adapter);
        }
    }
    Ok(changes)
}

fn structural_values(old: &Entity, new: &Entity) -> Vec<(&'static str, Value, Value)> {
    let mut old_services = old.services.clone();
    let mut new_services = new.services.clone();
    old_services.sort();
    new_services.sort();
    let mut old_references = old.references.clone();
    let mut new_references = new.references.clone();
    old_references.sort();
    new_references.sort();
    vec![
        ("name", json!(old.name), json!(new.name)),
        ("parent", json!(old.parent), json!(new.parent)),
        ("services", json!(old_services), json!(new_services)),
        ("references", json!(old_references), json!(new_references)),
        ("native", json!(old.native), json!(new.native)),
    ]
}

fn push(
    changes: &mut Vec<Change>,
    entity: &Entity,
    kind: ChangeKind,
    details: Value,
    adapter: &impl Adapter,
) {
    let (severity, impacts) = adapter.classify(entity, kind, &details);
    let native = adapter.change_location(
        entity,
        details.get("pointer").and_then(Value::as_str).unwrap_or(""),
    );
    let mut change = Change {
        id: String::new(),
        subject: entity.id.clone(),
        kind,
        severity,
        impacts,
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
    changes.push(change);
}
fn added(kind: EntityKind) -> ChangeKind {
    match kind {
        EntityKind::Service => ChangeKind::ServiceAdded,
        EntityKind::Operation => ChangeKind::OperationAdded,
        EntityKind::Type => ChangeKind::TypeAdded,
        EntityKind::Field => ChangeKind::FieldAdded,
        EntityKind::Argument => ChangeKind::ArgumentAdded,
        EntityKind::Result => ChangeKind::ResultAdded,
        EntityKind::Value => ChangeKind::EnumValueAdded,
    }
}
fn removed(kind: EntityKind) -> ChangeKind {
    match kind {
        EntityKind::Service => ChangeKind::ServiceRemoved,
        EntityKind::Operation => ChangeKind::OperationRemoved,
        EntityKind::Type => ChangeKind::TypeRemoved,
        EntityKind::Field => ChangeKind::FieldRemoved,
        EntityKind::Argument => ChangeKind::ArgumentRemoved,
        EntityKind::Result => ChangeKind::ResultRemoved,
        EntityKind::Value => ChangeKind::EnumValueRemoved,
    }
}

/// Validate a vendor-extension name (`x-*`) for `--include-extensions` and
/// `--exclude-extension`.
pub(crate) fn validate_extension_name(name: &str) -> anyhow::Result<&str> {
    anyhow::ensure!(
        name.starts_with("x-") && name.len() > 2 && !name.chars().any(char::is_whitespace),
        "Invalid extension name '{name}': expected a non-empty 'x-*' vendor extension (for example x-internal)"
    );
    Ok(name)
}

/// Parse repeatable and/or comma-delimited `x-*` vendor-extension names into a
/// sorted, deduplicated list.
pub fn parse_extension_names<'a, I>(raw: I) -> anyhow::Result<Vec<String>>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut names = std::collections::BTreeSet::new();
    for entry in raw {
        if entry.is_empty() {
            validate_extension_name(entry)?;
        }
        for part in entry.split(',') {
            validate_extension_name(part)?;
            names.insert(part.to_owned());
        }
    }
    Ok(names.into_iter().collect())
}

#[cfg(feature = "openapi")]
const SCHEMA_MAPS: &[&str] = &[
    "properties",
    "patternProperties",
    "definitions",
    "$defs",
    "dependentSchemas",
];
#[cfg(feature = "openapi")]
const SCHEMA_CHILDREN: &[&str] = &[
    "schema",
    "items",
    "not",
    "additionalProperties",
    "if",
    "then",
    "else",
    "unevaluatedProperties",
    "unevaluatedItems",
    "contains",
    "propertyNames",
    "contentSchema",
];
#[cfg(feature = "openapi")]
const SCHEMA_ARRAYS: &[&str] = &["allOf", "oneOf", "anyOf", "prefixItems"];

/// The role this consumer gives the value of `key` in a schema, for the
/// grammar-agreement test (`value::schema_grammar_consumers_agree`).
#[cfg(all(test, feature = "openapi"))]
pub(crate) fn schema_key_role(key: &str) -> &'static str {
    if SCHEMA_MAPS.contains(&key) {
        "map"
    } else if SCHEMA_ARRAYS.contains(&key) {
        "list"
    } else if SCHEMA_CHILDREN.contains(&key) {
        "schema"
    } else if matches!(key, "required" | "enum") {
        "set"
    } else {
        "opaque"
    }
}

// Strip descriptive annotations only at schema objects, not named property keys.
#[cfg(feature = "openapi")]
pub(super) fn semantic_attributes(value: &Value, declares: &dyn Fn(&str) -> bool) -> Value {
    // A schema-position boolean canonicalises to its assertion-equivalent
    // object form (#167), so a respelling (`true` -> `{}`) is not a type fact.
    match value {
        Value::Bool(true) => return json!({}),
        Value::Bool(false) => return json!({"not": {}}),
        _ => {}
    }
    let Some(map) = value.as_object() else {
        return value.clone();
    };
    let mut output = serde_json::Map::new();
    for (key, child) in map {
        // Derive the stripped set from `ANNOTATION_KEYS`, minus `deprecated`:
        // a `deprecated` edit is a reported fact in the neutral contract, so it
        // cannot be stripped here. Schema-level `examples` is semantic (#167).
        let annotation =
            crate::utils::ANNOTATION_KEYS.contains(&key.as_str()) && key != "deprecated";
        // `nullable: false` beside a declared reference says nothing.
        let idle = crate::resolve::is_idle(map, key)
            && crate::resolve::component_ref(map).is_some_and(|name| declares(&name));
        if annotation || key.starts_with("x-") || idle {
            continue;
        }
        let normalized = if key == "required" || key == "enum" {
            if let Some(items) = child.as_array() {
                let mut items = items.clone();
                items.sort_by_key(crate::diff::json::canonical_json);
                Value::Array(items)
            } else {
                child.clone()
            }
        } else if SCHEMA_MAPS.contains(&key.as_str()) {
            child
                .as_object()
                .map(|members| {
                    Value::Object(
                        members
                            .iter()
                            .map(|(name, schema)| {
                                (name.clone(), semantic_attributes(schema, declares))
                            })
                            .collect(),
                    )
                })
                .unwrap_or_else(|| child.clone())
        } else if key == "type" {
            let mut union = child.clone();
            crate::utils::canonicalize_type_union(&mut union);
            union
        } else if SCHEMA_CHILDREN.contains(&key.as_str()) {
            semantic_attributes(child, declares)
        } else if SCHEMA_ARRAYS.contains(&key.as_str()) {
            match child {
                Value::Array(items) => Value::Array(
                    items
                        .iter()
                        .map(|item| semantic_attributes(item, declares))
                        .collect(),
                ),
                // A pairing of the members (`diff::align`).
                Value::Object(members) if crate::diff::align::aligned(key, child).is_some() => {
                    let members = members.iter();
                    Value::Object(
                        members
                            .map(|(name, schema)| {
                                (name.clone(), semantic_attributes(schema, declares))
                            })
                            .collect(),
                    )
                }
                _ => child.clone(),
            }
        } else {
            child.clone()
        };
        output.insert(key.clone(), normalized);
    }
    Value::Object(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "openapi")]
    #[test]
    fn semantic_attributes_keeps_examples_and_canonicalizes_booleans() {
        assert_eq!(semantic_attributes(&json!(true), &|_| false), json!({}));
        assert_eq!(
            semantic_attributes(&json!(false), &|_| false),
            json!({"not": {}})
        );
        let old = json!({
            "type": "object",
            "examples": [1],
            "description": "old",
            "properties": {"a": {"type": "string", "description": "d"}},
            "prefixItems": [{"type": "string", "description": "d"}]
        });
        let new = json!({
            "type": "object",
            "examples": [2],
            "description": "new",
            "properties": {"a": {"type": "string", "description": "e"}},
            "prefixItems": [{"type": "string", "description": "e"}]
        });
        assert_eq!(
            semantic_attributes(&old, &|_| false),
            json!({
                "type": "object",
                "examples": [1],
                "properties": {"a": {"type": "string"}},
                "prefixItems": [{"type": "string"}]
            })
        );
        assert_eq!(
            semantic_attributes(&old, &|_| false)["examples"],
            json!([1])
        );
        assert_ne!(
            semantic_attributes(&old, &|_| false),
            semantic_attributes(&new, &|_| false)
        );
    }

    #[test]
    fn enum_as_str_matches_serde_serialization() {
        for format in [Format::Openapi, Format::Graphql, Format::Protobuf] {
            assert_eq!(json!(format).as_str().unwrap(), format.as_str());
        }
        for kind in [
            EntityKind::Service,
            EntityKind::Operation,
            EntityKind::Type,
            EntityKind::Field,
            EntityKind::Argument,
            EntityKind::Result,
            EntityKind::Value,
        ] {
            assert_eq!(json!(kind).as_str().unwrap(), kind.as_str());
        }
        for kind in [
            ChangeKind::ServiceAdded,
            ChangeKind::ServiceRemoved,
            ChangeKind::OperationAdded,
            ChangeKind::OperationRemoved,
            ChangeKind::OperationRenamed,
            ChangeKind::OperationMoved,
            ChangeKind::TypeAdded,
            ChangeKind::TypeRemoved,
            ChangeKind::TypeKindChanged,
            ChangeKind::ArgumentAdded,
            ChangeKind::ArgumentRemoved,
            ChangeKind::ArgumentRequiredChanged,
            ChangeKind::ArgumentTypeChanged,
            ChangeKind::FieldAdded,
            ChangeKind::FieldRemoved,
            ChangeKind::FieldTypeChanged,
            ChangeKind::FieldRequiredChanged,
            ChangeKind::NullabilityChanged,
            ChangeKind::EnumValueAdded,
            ChangeKind::EnumValueRemoved,
            ChangeKind::DeprecatedChanged,
            ChangeKind::SecurityChanged,
            ChangeKind::DefaultChanged,
            ChangeKind::PaginationChanged,
            ChangeKind::DescriptionChanged,
            ChangeKind::EnumValueDescriptionChanged,
            ChangeKind::ExtensionChanged,
            ChangeKind::WireIdentityChanged,
            ChangeKind::ResultAdded,
            ChangeKind::ResultRemoved,
            ChangeKind::ConstraintChanged,
        ] {
            assert_eq!(json!(kind).as_str().unwrap(), kind.as_str());
        }
    }
    #[cfg(feature = "openapi")]
    fn parse_contract_spec(value: &Value) -> crate::ApiDocumentation {
        crate::parse_openapi_bytes(&serde_json::to_vec(value).unwrap(), "json", None).unwrap()
    }

    #[cfg(feature = "openapi")]
    fn contract_spec() -> Value {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {
                "/v1/items": {"get": {"operationId": "listItems", "responses": {"200": {
                    "description": "ok", "content": {"application/json": {
                        "schema": {"$ref": "#/components/schemas/Shared"}
                    }}
                }}}}
            },
            "webhooks": {"itemCreated": {"post": {
                "requestBody": {"content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/Shared"}
                }}},
                "responses": {"200": {"description": "Acknowledged"}}
            }}},
            "components": {"schemas": {"Shared": {"type": "object",
                "properties": {"id": {"type": "string"}}}}}
        })
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn cite_round_trips_every_entity() {
        let surface = crate::contract::openapi::adapt(&parse_contract_spec(&contract_spec()));
        for entity in &surface.entities {
            let cited = surface.cite(entity);
            assert_eq!(
                entity_id(cited.format, entity.kind, &cited.coordinate),
                entity.id,
                "citation round-trip failed for {entity:?}"
            );
            let resolved = surface
                .entities
                .iter()
                .find(|other| other.id == cited.id)
                .unwrap_or_else(|| panic!("{cited:?} does not resolve"));
            assert_eq!(resolved.id, entity.id);
        }
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn every_use_id_resolves() {
        let old = contract_spec();
        let mut new = old.clone();
        new["paths"] = json!({
            "/v2/items": {"get": {"operationId": "listItems", "responses": {"200": {
                "description": "ok", "content": {"application/json": {
                    "schema": {"$ref": "#/components/schemas/Shared"}
                }}
            }}}}
        });
        new["components"]["schemas"]["Shared"]["properties"]["id"]["type"] = json!("integer");
        let old_api = parse_contract_spec(&old);
        let new_api = parse_contract_spec(&new);
        let old_surface = crate::contract::openapi::adapt(&old_api);
        let new_surface = crate::contract::openapi::adapt(&new_api);
        let changes = crate::contract::openapi::diff_with(
            &old_api,
            &new_api,
            crate::diff::EndpointMatching::Moves,
        )
        .unwrap();
        let ids: std::collections::HashSet<&str> = old_surface
            .entities
            .iter()
            .chain(&new_surface.entities)
            .map(|entity| entity.id.as_str())
            .collect();
        for change in &changes {
            for id in &change.uses {
                assert!(
                    ids.contains(id.as_str()),
                    "{id} does not resolve: {change:#?}"
                );
            }
        }
    }
}
