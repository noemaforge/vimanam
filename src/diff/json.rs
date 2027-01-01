//! JSON output for `vimanam diff` (#98): a machine-readable rendering of a
//! [`SpecDiff`] with a stable, content-derived ID per change.
//!
//! The output types here are **serializable and deserializable** and kept separate from the
//! domain types in [`crate::diff`]: the JSON contract must not drift when the
//! internals are refactored, so `Change`/`ChangeKind`/`ValueChange` stay
//! serde-free. Field declaration order on the structs sets the pretty-printed
//! key order and is deterministic.
//!
//! # Change identity
//!
//! Every record carries `id = "vc1_" + hex(SHA-256(canonical_bytes))` where
//! `canonical_bytes` is the canonical JSON (object keys sorted recursively in
//! byte order, compact separators) of `{ "v": 1, "endpoint": …, "kind": …,
//! "details": … }` — exactly the values emitted in the record, so the hash
//! input and the output can't disagree. Severity, display strings, timestamps,
//! file paths and `file_sha256` are deliberately left out: a future change to
//! the severity rule table must not change any ID. The `vc1_` prefix and the
//! `"v": 1` field both version the construction; any future change to it bumps
//! both.
//!
//! # Shared components
//!
//! A change inside a `$ref` target is found once per component (#181) but
//! still yields one record per affected operation schema (parameter, request
//! body or response), each with its own ID because the endpoint is part of
//! the hash input: the usual `parameter_schema_changed`,
//! `request_schema_changed` or `response_schema_changed` kind, with
//! `component` (and `old_component` when a reference was retargeted) in
//! `details`, and a `pointer` relative to that component. Before 2.3.0 there
//! was one record per reference *path*, with the pointer into the fully
//! inlined schema.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use crate::diff::{
    Change, ChangeKind, ComponentRef, Deltas, FailClosed, Location, SecurityChange, Severity,
    SpecDiff, UseLocation, ValueChange, ValueChangeKind, locate, severity,
};
use crate::report::EndpointRef;
use crate::utils::decode_json_pointer_token;

// ── output types ────────────────────────────────────────────────────────────

/// The complete JSON document printed by `vimanam diff --format json`.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonDiff {
    /// JSON contract version; currently `1`.
    pub schema_version: u8,
    /// Generator name and package version.
    pub generator: JsonGenerator,
    /// API identity and raw input hash for the old spec.
    pub old: JsonSide,
    /// API identity and raw input hash for the new spec.
    pub new: JsonSide,
    /// Endpoint and severity counts.
    pub summary: JsonSummary,
    /// Changes in deterministic spec order.
    pub changes: Vec<JsonChange>,
    /// Present only under `--report`; the key is omitted (never `null`)
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deltas: Option<JsonDeltas>,
}

impl JsonDiff {
    /// Whether any breaking record remains unaccepted.
    pub fn has_breaking(&self) -> bool {
        self.summary.breaking > self.summary.accepted.breaking
    }
}

/// Identity of the binary/library that produced the document.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonGenerator {
    /// The declared name.
    pub name: String,
    /// Declared version.
    pub version: String,
}

/// API identity and raw-file hash for one side of the comparison.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonSide {
    /// Declared title.
    pub title: String,
    /// Declared version.
    pub version: String,
    /// SHA-256 of the original input file bytes exactly as read from disk,
    /// before any parsing. Reformatting a spec changes this hash but not the
    /// change IDs.
    pub file_sha256: String,
}

/// Counts of changes accepted by an accept-file entry, by severity. Shared by
/// the v1 and v2 JSON summaries; omitted from both when all three are zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcceptedSummary {
    /// Accepted breaking changes.
    pub breaking: usize,
    /// Accepted non-breaking changes.
    pub non_breaking: usize,
    /// Accepted changes needing review.
    pub review: usize,
}

impl AcceptedSummary {
    /// Whether no accepted change is counted in any severity.
    pub fn is_zero(&self) -> bool {
        self.breaking == 0 && self.non_breaking == 0 && self.review == 0
    }
}

/// Counts matching the human-readable diff summary. The severity counts
/// count records, so a shared-component change counts once per affected
/// operation schema (the Markdown summary counts it once per direction).
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonSummary {
    /// Number of operations added.
    pub endpoints_added: usize,
    /// Number of operations removed.
    pub endpoints_removed: usize,
    /// Number of distinct surviving operations with changes.
    pub endpoints_changed: usize,
    /// Number of breaking changes.
    pub breaking: usize,
    /// Number of additive or relaxing changes.
    pub non_breaking: usize,
    /// Number of changes requiring usage-specific review.
    pub review: usize,
    /// Accepted changes by severity; omitted when all zero.
    #[serde(default, skip_serializing_if = "AcceptedSummary::is_zero")]
    pub accepted: AcceptedSummary,
}

/// Whether a boolean is false, for `skip_serializing_if` on additive flags.
pub(crate) fn is_false(value: &bool) -> bool {
    !*value
}

/// One endpoint-attributed contract change with a stable ID.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonChange {
    /// Stable content-derived change identifier, prefixed with `vc1_`.
    pub id: String,
    /// The HTTP operation to which this change is attributed.
    pub endpoint: JsonEndpoint,
    /// The concrete difference or operation applied at this location.
    pub kind: JsonChangeKind,
    /// Impact on existing clients.
    pub severity: JsonSeverity,
    /// Insertion-ordered contract detail fields for this change kind.
    pub details: JsonDetails,
    /// Context, not identity: this record was accepted by an accept-file
    /// entry. Omitted when false and excluded from the `vc1_` ID.
    #[serde(default, skip_serializing_if = "is_false")]
    pub accepted: bool,
    /// Context, not identity: reason from the matching accept entry. Omitted
    /// when absent and excluded from the `vc1_` ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_reason: Option<String>,
}

/// Exact HTTP method/path identity used by the diff.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonEndpoint {
    /// Uppercase HTTP method.
    pub method: String,
    /// Exact path template from the spec, without a Swagger 2 `basePath`.
    pub path: String,
}

/// Stable snake_case change kind in JSON contract version 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JsonChangeKind {
    /// An operation exists only in the new spec.
    EndpointAdded,
    /// An operation from the old spec was removed.
    EndpointRemoved,
    /// An operation moved to a new path. Only produced by move matching,
    /// which `--contract 1` never uses.
    EndpointMoved,
    /// A parameter was added to a surviving operation.
    ParameterAdded,
    /// A parameter was removed from a surviving operation.
    ParameterRemoved,
    /// A parameter changed between optional and required.
    ParameterRequiredChanged,
    /// An unambiguous parameter moved to a different location.
    ParameterLocationChanged,
    /// A parameter schema has a field-level change.
    ParameterSchemaChanged,
    /// A response status was added.
    ResponseAdded,
    /// A response status was removed.
    ResponseRemoved,
    /// An operationId changed, appeared, or disappeared.
    OperationIdChanged,
    /// An operation changed its deprecation flag.
    DeprecatedChanged,
    /// What a caller has to send to be authorized changed.
    SecurityChanged,
    /// A request-body schema has a field-level change.
    RequestSchemaChanged,
    /// A response schema has a field-level change.
    ResponseSchemaChanged,
    /// A request body accepts a media type it did not.
    RequestMediaTypeAdded,
    /// A request body no longer accepts a media type.
    RequestMediaTypeRemoved,
    /// A response offers a media type it did not.
    ResponseMediaTypeAdded,
    /// A response no longer offers a media type.
    ResponseMediaTypeRemoved,
}

impl JsonChangeKind {
    /// Stable snake_case name matching serde serialization.
    #[cfg(feature = "openapi")]
    pub(crate) fn as_str(&self) -> &'static str {
        match self {
            JsonChangeKind::EndpointAdded => "endpoint_added",
            JsonChangeKind::EndpointRemoved => "endpoint_removed",
            JsonChangeKind::EndpointMoved => "endpoint_moved",
            JsonChangeKind::ParameterAdded => "parameter_added",
            JsonChangeKind::ParameterRemoved => "parameter_removed",
            JsonChangeKind::ParameterRequiredChanged => "parameter_required_changed",
            JsonChangeKind::ParameterLocationChanged => "parameter_location_changed",
            JsonChangeKind::ParameterSchemaChanged => "parameter_schema_changed",
            JsonChangeKind::ResponseAdded => "response_added",
            JsonChangeKind::ResponseRemoved => "response_removed",
            JsonChangeKind::OperationIdChanged => "operation_id_changed",
            JsonChangeKind::DeprecatedChanged => "deprecated_changed",
            JsonChangeKind::SecurityChanged => "security_changed",
            JsonChangeKind::RequestSchemaChanged => "request_schema_changed",
            JsonChangeKind::ResponseSchemaChanged => "response_schema_changed",
            JsonChangeKind::RequestMediaTypeAdded => "request_media_type_added",
            JsonChangeKind::RequestMediaTypeRemoved => "request_media_type_removed",
            JsonChangeKind::ResponseMediaTypeAdded => "response_media_type_added",
            JsonChangeKind::ResponseMediaTypeRemoved => "response_media_type_removed",
        }
    }
}

/// Impact classification used by the JSON contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JsonSeverity {
    /// Existing API clients can break.
    Breaking,
    /// An additive or relaxing change.
    NonBreaking,
    /// Impact depends on client usage and needs review.
    Review,
}

/// The `details` object of a change record: an insertion-ordered map whose key
/// order follows the contract table (deterministic under serde_json's
/// `preserve_order`). Newtype so the record serialises it as a bare object.
/// Records of operations that share a change share the map.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonDetails(
    /// Contract detail fields in deterministic insertion order.
    pub Arc<serde_json::Map<String, Value>>,
);

/// Field-level schema difference embedded in the details of a schema change.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonSchemaChange {
    /// RFC 6901 pointer exactly as the differ emits it. It addresses the
    /// *resolved, canonicalised* schema (`$ref`s inlined, annotation keywords
    /// stripped), not necessarily a location in the input file.
    pub pointer: String,
    /// What the pointer addresses, per the schema grammar (`locate`).
    pub target: JsonTarget,
    /// The decoded last pointer segment when the target is a named member;
    /// `null` otherwise.
    pub member: Option<String>,
    /// Whether the schema value was added, removed, or changed.
    pub operation: JsonOperation,
    /// Old schema value, distinguishing absence from JSON null.
    pub before: JsonPresence,
    /// New schema value, distinguishing absence from JSON null.
    pub after: JsonPresence,
    /// The change is in, or is, a member of a `oneOf` that may match a value
    /// another member matches too, and that decides its severity. Written only
    /// when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_overlap: bool,
    /// A union member that accepts `null` came or went, and the other side
    /// accepts `null` as well. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub null_on_both_sides: bool,
    /// The `allOf` member that came or went declares properties, or may. Written
    /// only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub declares_properties: bool,
    /// The union member that came accepts `null`, or may, though it does not write
    /// so itself. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accepts_null: bool,
    /// An `unevaluatedProperties` or `unevaluatedItems` may depend on what the
    /// `allOf` member that came or went evaluates. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub feeds_unevaluated: bool,
    /// The `allOf` member that came or went refers to a schema that accepts
    /// everything. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asserts_nothing: bool,
    /// The bound refuses nothing that the old version accepted. Written only when
    /// true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refuses_nothing: bool,
    /// Together with the other keywords of the schema the limit became stricter,
    /// which these values do not say. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tightens_bound: bool,
    /// The same for a limit that became looser. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub loosens_bound: bool,
    /// It is not certain what is in force beside a `$ref` around the bound, and that
    /// decides its severity. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub siblings_unclear: bool,
}

/// Schema-grammar classification of a canonical JSON pointer.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JsonTarget {
    /// The schema type keyword.
    Type,
    /// A named member of a required set.
    RequiredMember,
    /// A member of an enum set.
    EnumMember,
    /// A named property schema.
    Property,
    /// The additionalProperties keyword.
    AdditionalProperties,
    /// The nullable keyword.
    Nullable,
    /// Another schema keyword or value.
    Other,
}

/// The operation applied at a schema pointer.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum JsonOperation {
    /// A value exists only in the new schema.
    Added,
    /// A value exists only in the old schema.
    Removed,
    /// A value differs between the old and new schemas.
    Changed,
}

/// Either `{ "present": false }` or `{ "present": true, "value": <json> }`.
/// A present `value` may legitimately be JSON `null` (`default: null`,
/// `enum: [null]`) — that is distinct from absence.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonPresence {
    /// Whether the value exists at this location.
    pub present: bool,
    /// The present JSON value, including `Some(Value::Null)`; `None` means absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default, deserialize_with = "deserialize_present_value")]
    pub value: Option<Value>,
}

/// Optional hygiene and full-detail token estimates for both specs.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonDeltas {
    /// Whole-document hygiene counts in report order.
    pub hygiene: Vec<JsonHygieneRow>,
    /// Whole-document token estimates.
    pub tokens: JsonTokenEstimate,
}

/// One hygiene check and its old/new counts.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonHygieneRow {
    /// Hygiene check label.
    pub check: String,
    /// The value or count in the old spec.
    pub old: usize,
    /// The value or count in the new spec.
    pub new: usize,
}

/// Old/new token estimates and their render/estimation profile.
#[derive(Debug, Serialize, Deserialize)]
pub struct JsonTokenEstimate {
    /// The value or count in the old spec.
    pub old: usize,
    /// The value or count in the new spec.
    pub new: usize,
    /// Token-estimation heuristic, currently `chars/4`.
    pub estimate: String,
    /// Render profile used for estimates, currently `full+schemas`.
    pub detail: String,
}

// `Option<Value>` normally deserializes both a missing key and null as None.
// The contract distinguishes those cases: an explicit null is a present value.
fn deserialize_present_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

// ── construction ────────────────────────────────────────────────────────────

/// Builds the JSON document for a [`SpecDiff`]. `old_sha`/`new_sha` are the
/// lowercase-hex SHA-256 of the original input file bytes; `deltas` is passed
/// only under `--report`.
pub fn to_json(diff: &SpecDiff, deltas: Option<&Deltas>, old_sha: &str, new_sha: &str) -> JsonDiff {
    let mut shared = SharedDetails::default();
    let changes: Vec<JsonChange> = diff
        .changes
        .iter()
        .flat_map(|change| json_records(change, &mut shared))
        .collect();
    let count = |level: JsonSeverity| {
        changes
            .iter()
            .filter(|change| change.severity == level)
            .count()
    };
    JsonDiff {
        schema_version: 1,
        generator: JsonGenerator {
            name: "vimanam".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
        old: JsonSide {
            title: diff.old_title.clone(),
            version: diff.old_version.clone(),
            file_sha256: old_sha.to_string(),
        },
        new: JsonSide {
            title: diff.new_title.clone(),
            version: diff.new_version.clone(),
            file_sha256: new_sha.to_string(),
        },
        summary: JsonSummary {
            endpoints_added: diff.endpoints_added(),
            endpoints_removed: diff.endpoints_removed(),
            endpoints_changed: diff.endpoints_changed(),
            breaking: count(JsonSeverity::Breaking),
            non_breaking: count(JsonSeverity::NonBreaking),
            review: count(JsonSeverity::Review),
            accepted: AcceptedSummary::default(),
        },
        changes,
        deltas: json_deltas(deltas),
    }
}

/// Converts whole-document hygiene and token deltas into their JSON shape.
pub(crate) fn json_deltas(deltas: Option<&Deltas>) -> Option<JsonDeltas> {
    deltas.map(|deltas| JsonDeltas {
        hygiene: deltas
            .hygiene
            .iter()
            .map(|(check, old, new)| JsonHygieneRow {
                check: (*check).to_string(),
                old: *old,
                new: *new,
            })
            .collect(),
        tokens: JsonTokenEstimate {
            old: deltas.tokens_old,
            new: deltas.tokens_new,
            estimate: "chars/4".to_string(),
            detail: "full+schemas".to_string(),
        },
    })
}

/// The stable ID of a change record: `vc1_` + hex(SHA-256(canonical_json({
/// v, endpoint, kind, details }))). Derived from the serialised record
/// itself, so the hash input can never disagree with the emitted document.
pub fn change_id(change: &JsonChange) -> String {
    // As the record serialises them.
    let value = |of: serde_json::Result<Value>| of.expect("ID input always serialises");
    let endpoint = value(serde_json::to_value(&change.endpoint));
    let kind = value(serde_json::to_value(&change.kind));
    format!(
        "vc1_{}",
        canonical_object_sha256_hex(&[
            ("details", CanonicalField::Object(&change.details.0)),
            ("endpoint", CanonicalField::Value(&endpoint)),
            ("kind", CanonicalField::Value(&kind)),
            ("v", CanonicalField::U64(1)),
        ])
    )
}

/// The records of one change: one, or for a shared-component change one per
/// affected use (see the module docs).
fn json_records(change: &Change, shared: &mut SharedDetails<JsonDetails>) -> Vec<JsonChange> {
    let level = severity(change);
    match &change.kind {
        ChangeKind::ComponentSchemaChanged {
            component,
            change: value,
            negated,
            fail_closed,
            uses,
            ..
        } => uses
            .iter()
            .map(|use_| {
                let (kind, details) = component_kind_and_details(
                    component,
                    *negated,
                    *fail_closed,
                    value,
                    &use_.location,
                );
                record(&use_.endpoint, (kind, details), level)
            })
            .collect(),
        kind => {
            let details = shared.kind_and_details(kind, |details| details);
            vec![record(&change.endpoint, details, level)]
        }
    }
}

#[cfg(test)]
fn json_change(change: &Change) -> JsonChange {
    record(
        &change.endpoint,
        json_kind_and_details(&change.kind),
        severity(change),
    )
}

fn record(
    endpoint: &EndpointRef,
    (kind, details): (JsonChangeKind, JsonDetails),
    level: Severity,
) -> JsonChange {
    let mut record = JsonChange {
        id: String::new(),
        endpoint: JsonEndpoint {
            method: endpoint.method.clone(),
            path: endpoint.path.clone(),
        },
        kind,
        severity: level.into(),
        details,
        accepted: false,
        accept_reason: None,
    };
    record.id = change_id(&record);
    record
}

/// The details of security changes as `T`. Thousands of operations can inherit
/// one requirement and share its change: all of them share its details too.
pub(crate) struct SharedDetails<T>(HashMap<(*const SecurityChange, bool), T>);

impl<T> Default for SharedDetails<T> {
    fn default() -> Self {
        SharedDetails(HashMap::new())
    }
}

impl<T: Clone> SharedDetails<T> {
    /// [`json_kind_and_details`], the details through `form`. The changes of
    /// all calls have to be alive together.
    pub(crate) fn kind_and_details(
        &mut self,
        kind: &ChangeKind,
        form: impl FnOnce(JsonDetails) -> T,
    ) -> (JsonChangeKind, T) {
        let build = || {
            let (kind, details) = json_kind_and_details(kind);
            (kind, form(details))
        };
        let ChangeKind::SecurityChanged { change, inherited } = kind else {
            return build();
        };
        let details = self
            .0
            .entry((Arc::as_ptr(change), *inherited))
            .or_insert_with(|| build().1);
        (JsonChangeKind::SecurityChanged, details.clone())
    }
}

/// Builds the insertion-ordered details map for a record.
fn details(entries: Vec<(&'static str, Value)>) -> JsonDetails {
    let entries = entries
        .into_iter()
        .map(|(key, value)| (key.to_string(), value));
    JsonDetails(Arc::new(entries.collect()))
}

/// The `(kind, details)` of a shared-component change's record for one use:
/// the kind that use's own schema changes have, plus `component` (and
/// `old_component` for a retargeted reference, `under_not` when the use
/// reaches it through `not`) before `schema_change`.
pub(crate) fn component_kind_and_details(
    component: &ComponentRef,
    negated: bool,
    fail_closed: Option<FailClosed>,
    change: &ValueChange,
    location: &UseLocation,
) -> (JsonChangeKind, JsonDetails) {
    use serde_json::json;
    let (kind, mut entries) = match location {
        UseLocation::Parameter { name, location } => (
            JsonChangeKind::ParameterSchemaChanged,
            vec![("name", json!(name)), ("location", json!(location))],
        ),
        UseLocation::RequestBody { media_type, .. } => (
            JsonChangeKind::RequestSchemaChanged,
            with_media_type(Vec::new(), media_type),
        ),
        UseLocation::Response { status, media_type } => (
            JsonChangeKind::ResponseSchemaChanged,
            with_media_type(vec![("status", json!(status))], media_type),
        ),
    };
    entries.extend(component_entries(component, negated, fail_closed));
    entries.push(("schema_change", json!(json_schema_change(change))));
    (kind, details(entries))
}

/// `component`, plus `old_component` when the reference was retargeted and
/// `under_not: true` when the uses reach the component through `not`, and
/// `fail_closed` (`unparsed_definition` or `expansion_cut`) when the change
/// fails closed (each only then, so other records keep their IDs).
pub(crate) fn component_entries(
    component: &ComponentRef,
    negated: bool,
    fail_closed: Option<FailClosed>,
) -> Vec<(&'static str, Value)> {
    let mut entries = vec![("component", Value::String(component.new.clone()))];
    if component.renamed() {
        entries.push(("old_component", Value::String(component.old.clone())));
    }
    if negated {
        entries.push(("under_not", Value::Bool(true)));
    }
    if let Some(reason) = fail_closed {
        entries.push(("fail_closed", Value::String(reason.as_str().into())));
    }
    entries
}

/// `entries` plus `media_type` when the body or response was compared media
/// type by media type (#154); unchanged otherwise, so records of a body or
/// response compared by its one schema keep their IDs.
fn with_media_type(
    mut entries: Vec<(&'static str, Value)>,
    media_type: &Option<String>,
) -> Vec<(&'static str, Value)> {
    if let Some(media_type) = media_type {
        entries.push(("media_type", Value::String(media_type.clone())));
    }
    entries
}

/// `entries` plus `fail_closed` (the reason) when the change fails closed;
/// unchanged otherwise, so other records keep their IDs.
fn with_fail_closed(
    mut entries: Vec<(&'static str, Value)>,
    fail_closed: Option<FailClosed>,
) -> Vec<(&'static str, Value)> {
    if let Some(reason) = fail_closed {
        entries.push(("fail_closed", Value::String(reason.as_str().into())));
    }
    entries
}

/// Maps a [`ChangeKind`] to its contract `(kind, details)` pair. One arm per
/// variant, so adding a variant fails to compile here instead of silently
/// missing from the JSON contract. A shared-component change maps to the
/// record of its first use (the change's own `endpoint`).
pub(crate) fn json_kind_and_details(kind: &ChangeKind) -> (JsonChangeKind, JsonDetails) {
    use serde_json::json;

    match kind {
        ChangeKind::EndpointAdded => (JsonChangeKind::EndpointAdded, details(Vec::new())),
        ChangeKind::EndpointRemoved { was_deprecated } => (
            JsonChangeKind::EndpointRemoved,
            details(vec![("was_deprecated", json!(was_deprecated))]),
        ),
        ChangeKind::EndpointMoved {
            from,
            matched_by,
            old_operation_id,
            new_operation_id,
        } => {
            let mut entries = vec![
                ("old_method", json!(from.method)),
                ("old_path", json!(from.path)),
                ("matched_by", json!(matched_by.as_str())),
            ];
            if old_operation_id != new_operation_id {
                entries.push(("old_operation_id", json!(old_operation_id)));
                entries.push(("new_operation_id", json!(new_operation_id)));
            }
            (JsonChangeKind::EndpointMoved, details(entries))
        }
        ChangeKind::ParameterAdded {
            name,
            location,
            required,
        } => (
            JsonChangeKind::ParameterAdded,
            details(vec![
                ("name", json!(name)),
                ("location", json!(location)),
                ("required", json!(required)),
            ]),
        ),
        ChangeKind::ParameterRemoved { name, location } => (
            JsonChangeKind::ParameterRemoved,
            details(vec![("name", json!(name)), ("location", json!(location))]),
        ),
        ChangeKind::ParameterRequiredChanged {
            name,
            location,
            now_required,
        } => (
            JsonChangeKind::ParameterRequiredChanged,
            details(vec![
                ("name", json!(name)),
                ("location", json!(location)),
                ("now_required", json!(now_required)),
            ]),
        ),
        ChangeKind::ParameterLocationChanged {
            name,
            old_location,
            new_location,
        } => (
            JsonChangeKind::ParameterLocationChanged,
            details(vec![
                ("name", json!(name)),
                ("old_location", json!(old_location)),
                ("new_location", json!(new_location)),
            ]),
        ),
        ChangeKind::ParameterSchemaChanged {
            name,
            location,
            change,
            fail_closed,
        } => (
            JsonChangeKind::ParameterSchemaChanged,
            details(with_fail_closed(
                vec![
                    ("name", json!(name)),
                    ("location", json!(location)),
                    ("schema_change", json!(json_schema_change(change))),
                ],
                *fail_closed,
            )),
        ),
        ChangeKind::ResponseAdded { status } => (
            JsonChangeKind::ResponseAdded,
            details(vec![("status", json!(status))]),
        ),
        ChangeKind::ResponseRemoved { status } => (
            JsonChangeKind::ResponseRemoved,
            details(vec![("status", json!(status))]),
        ),
        // The IR really has Option<String> here, so `null` is a legitimate
        // value in the contract.
        ChangeKind::OperationIdChanged { old, new } => (
            JsonChangeKind::OperationIdChanged,
            details(vec![("old", json!(old)), ("new", json!(new))]),
        ),
        ChangeKind::DeprecatedChanged { now } => (
            JsonChangeKind::DeprecatedChanged,
            details(vec![("now", json!(now))]),
        ),
        ChangeKind::SecurityChanged { change, inherited } => {
            let mut entries = change.details();
            if *inherited {
                entries.insert("inherited".into(), json!(true));
            }
            if let Some(reason) = super::fail_closed_of(kind) {
                entries.insert("fail_closed".into(), json!(reason.as_str()));
            }
            (
                JsonChangeKind::SecurityChanged,
                JsonDetails(Arc::new(entries)),
            )
        }
        ChangeKind::RequestSchemaChanged {
            media_type,
            change,
            fail_closed,
        } => {
            let mut entries = with_media_type(Vec::new(), media_type);
            entries.push(("schema_change", json!(json_schema_change(change))));
            (
                JsonChangeKind::RequestSchemaChanged,
                details(with_fail_closed(entries, *fail_closed)),
            )
        }
        ChangeKind::ResponseSchemaChanged {
            status,
            media_type,
            change,
            fail_closed,
        } => {
            let mut entries = with_media_type(vec![("status", json!(status))], media_type);
            entries.push(("schema_change", json!(json_schema_change(change))));
            (
                JsonChangeKind::ResponseSchemaChanged,
                details(with_fail_closed(entries, *fail_closed)),
            )
        }
        ChangeKind::RequestMediaTypeAdded { media_type } => (
            JsonChangeKind::RequestMediaTypeAdded,
            details(vec![("media_type", json!(media_type))]),
        ),
        ChangeKind::RequestMediaTypeRemoved { media_type } => (
            JsonChangeKind::RequestMediaTypeRemoved,
            details(vec![("media_type", json!(media_type))]),
        ),
        ChangeKind::ResponseMediaTypeAdded { status, media_type } => (
            JsonChangeKind::ResponseMediaTypeAdded,
            details(vec![
                ("status", json!(status)),
                ("media_type", json!(media_type)),
            ]),
        ),
        ChangeKind::ResponseMediaTypeRemoved { status, media_type } => (
            JsonChangeKind::ResponseMediaTypeRemoved,
            details(vec![
                ("status", json!(status)),
                ("media_type", json!(media_type)),
            ]),
        ),
        ChangeKind::ComponentSchemaChanged {
            component,
            change,
            negated,
            fail_closed,
            uses,
            ..
        } => {
            component_kind_and_details(component, *negated, *fail_closed, change, &uses[0].location)
        }
    }
}

impl From<Severity> for JsonSeverity {
    fn from(severity: Severity) -> Self {
        match severity {
            Severity::Breaking => JsonSeverity::Breaking,
            Severity::NonBreaking => JsonSeverity::NonBreaking,
            Severity::Review => JsonSeverity::Review,
        }
    }
}

// ── schema_change ───────────────────────────────────────────────────────────

pub(crate) fn json_schema_change(change: &ValueChange) -> JsonSchemaChange {
    let at_root = change.pointer.is_empty();
    let (target, member) = target_and_member(&change.pointer);

    JsonSchemaChange {
        pointer: change.pointer.clone(),
        target,
        member,
        operation: match &change.kind {
            ValueChangeKind::Added(_) => JsonOperation::Added,
            ValueChangeKind::Removed(_) => JsonOperation::Removed,
            ValueChangeKind::Changed { old, new } => {
                // The differ encodes "no schema at all" as `Value::Null` at
                // the root pointer, so a root null side means the schema
                // appeared or vanished rather than changed to/from null.
                if at_root && old.is_null() {
                    JsonOperation::Added
                } else if at_root && new.is_null() {
                    JsonOperation::Removed
                } else {
                    JsonOperation::Changed
                }
            }
        },
        before: presence(old_side(&change.kind), at_root),
        after: presence(new_side(&change.kind), at_root),
        may_overlap: change.evidence.may_overlap,
        null_on_both_sides: change.evidence.null_on_both_sides,
        declares_properties: change.evidence.declares_properties,
        accepts_null: change.evidence.accepts_null,
        feeds_unevaluated: change.evidence.feeds_unevaluated,
        asserts_nothing: change.evidence.asserts_nothing,
        refuses_nothing: change.evidence.refuses_nothing,
        tightens_bound: change.evidence.tightens_bound,
        loosens_bound: change.evidence.loosens_bound,
        siblings_unclear: change.evidence.siblings_unclear,
    }
}

/// The entries for what a change's severity depends on beside its values, for a
/// record that has no [`JsonSchemaChange`]. Written only when true, so every
/// other record keeps its ID.
#[cfg(feature = "openapi")]
pub(crate) fn evidence_entries(
    evidence: super::Evidence,
) -> impl Iterator<Item = (&'static str, Value)> {
    let findings = evidence.findings().into_iter();
    findings
        .filter(|(_, _, holds)| *holds)
        .map(|(name, _, _)| (name, Value::Bool(true)))
}

fn old_side(kind: &ValueChangeKind) -> Option<&Value> {
    match kind {
        ValueChangeKind::Added(_) => None,
        ValueChangeKind::Removed(old) | ValueChangeKind::Changed { old, .. } => Some(old),
    }
}

fn new_side(kind: &ValueChangeKind) -> Option<&Value> {
    match kind {
        ValueChangeKind::Added(new) | ValueChangeKind::Changed { new, .. } => Some(new),
        ValueChangeKind::Removed(_) => None,
    }
}

fn presence(side: Option<&Value>, at_root: bool) -> JsonPresence {
    match side {
        // A side the `ValueChangeKind` does not carry is absent.
        None => JsonPresence {
            present: false,
            value: None,
        },
        // At the root pointer `Value::Null` means "no schema at all"
        // (`optional_schema_value`/`parameter_schema_value`); everywhere else
        // it is a real `null` value.
        Some(value) if at_root && value.is_null() => JsonPresence {
            present: false,
            value: None,
        },
        Some(value) => JsonPresence {
            present: true,
            value: Some(value.clone()),
        },
    }
}

/// Classifies a pointer with the schema grammar ([`locate`]) — never by
/// guessing from the last segment, so a property named `type` is a `property`,
/// not the `type` keyword.
fn target_and_member(pointer: &str) -> (JsonTarget, Option<String>) {
    let member = || -> Option<String> {
        pointer
            .rsplit('/')
            .next()
            .filter(|segment| !segment.is_empty())
            .map(|segment| decode_json_pointer_token(segment).into_owned())
    };

    match locate(pointer) {
        Location::Type => (JsonTarget::Type, None),
        Location::RequiredElement => (JsonTarget::RequiredMember, member()),
        Location::EnumElement => (JsonTarget::EnumMember, member()),
        // A whole `enum` keyword gained or lost; `other` keeps the published
        // target vocabulary unchanged.
        Location::Enum
        | Location::Const
        | Location::Alternative
        | Location::Conjunct
        | Location::Bound => (JsonTarget::Other, None),
        Location::Property => (JsonTarget::Property, member()),
        Location::AdditionalProperties => (JsonTarget::AdditionalProperties, None),
        Location::Nullable => (JsonTarget::Nullable, None),
        Location::Other => (JsonTarget::Other, None),
    }
}

// ── hashing helpers ─────────────────────────────────────────────────────────

/// Lowercase-hex SHA-256. Used for both `file_sha256` and change IDs.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

/// Serialises `value` as canonical JSON: object keys sorted recursively in
/// byte order, compact separators, strings and numbers as `serde_json`
/// serialises them. The crate enables serde_json's `preserve_order`, so maps
/// keep insertion order unless sorted explicitly — which is what makes the
/// change-ID hash input reproducible. (Not to be confused with
/// `utils::canonicalize_schema_value`, which strips schema annotation
/// keywords; that is schema semantics, this is serialisation.)
pub fn canonical_json(value: &Value) -> String {
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                keys.into_iter()
                    .map(|key| (key.clone(), canonical(&map[key])))
                    .collect::<serde_json::Map<String, Value>>()
                    .into()
            }
            Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
            other => other.clone(),
        }
    }

    canonical(value).to_string()
}

/// One value of [`canonical_object_sha256_hex`]'s object.
pub(crate) enum CanonicalField<'a> {
    /// A JSON string.
    Str(&'a str),
    /// A JSON number.
    U64(u64),
    /// Any JSON value, its object keys sorted on the way out.
    Value(&'a Value),
    /// The same for a JSON object.
    Object(&'a serde_json::Map<String, Value>),
}

/// [`sha256_hex`] of [`canonical_json`] of the object with `entries`, which
/// are given with their keys in byte order, without building the object or
/// its sorted copy: the canonical form is serialised straight into the hash
/// (#196). The bytes hashed are exactly `canonical_json`'s.
pub(crate) fn canonical_object_sha256_hex(entries: &[(&str, CanonicalField<'_>)]) -> String {
    use serde::ser::{SerializeMap, SerializeSeq, Serializer};

    /// `value` serialised as `canonical_json` serialises it.
    struct Canonical<'v>(&'v Value);
    impl Serialize for Canonical<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            match self.0 {
                Value::Object(map) => CanonicalObject(map).serialize(serializer),
                Value::Array(items) => {
                    let mut out = serializer.serialize_seq(Some(items.len()))?;
                    for item in items {
                        out.serialize_element(&Canonical(item))?;
                    }
                    out.end()
                }
                other => other.serialize(serializer),
            }
        }
    }
    struct CanonicalObject<'v>(&'v serde_json::Map<String, Value>);
    impl Serialize for CanonicalObject<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut entries: Vec<(&String, &Value)> = self.0.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            let mut out = serializer.serialize_map(Some(entries.len()))?;
            for (key, value) in entries {
                out.serialize_entry(key, &Canonical(value))?;
            }
            out.end()
        }
    }
    struct Object<'e, 'a>(&'e [(&'e str, CanonicalField<'a>)]);
    impl Serialize for Object<'_, '_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let mut out = serializer.serialize_map(Some(self.0.len()))?;
            for (key, field) in self.0 {
                match field {
                    CanonicalField::Str(text) => out.serialize_entry(key, text)?,
                    CanonicalField::U64(number) => out.serialize_entry(key, number)?,
                    CanonicalField::Value(value) => out.serialize_entry(key, &Canonical(value))?,
                    CanonicalField::Object(map) => {
                        out.serialize_entry(key, &CanonicalObject(map))?;
                    }
                }
            }
            out.end()
        }
    }
    /// Feeds whatever is written into the hash.
    struct Hashing(Sha256);
    impl std::io::Write for Hashing {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    debug_assert!(entries.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let mut hashing = Hashing(Sha256::new());
    serde_json::to_writer(&mut hashing, &Object(entries))
        .expect("serialising JSON values into a hash cannot fail");
    let mut hex = String::with_capacity(64);
    for byte in hashing.0.finalize() {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::EndpointRef;
    use serde_json::json;

    /// Builds a JSON record for `kind` on a fixed endpoint.
    fn record(kind: ChangeKind) -> JsonChange {
        json_change(&Change {
            endpoint: EndpointRef {
                method: "GET".to_string(),
                path: "/widgets".to_string(),
                surface: crate::models::OperationSurface::Path,
            },
            kind,
        })
    }

    /// `(kind string, details value)` of a record.
    fn contract(record: &JsonChange) -> (String, Value) {
        (
            serde_json::to_value(&record.kind)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string(),
            serde_json::to_value(&record.details).unwrap(),
        )
    }

    fn value_change(pointer: &str, kind: ValueChangeKind) -> ValueChange {
        ValueChange::new(pointer, kind)
    }

    // ── kind/details mapping: one test per ChangeKind variant ───────────────

    #[test]
    fn endpoint_added_maps_to_empty_details() {
        let (kind, details) = contract(&record(ChangeKind::EndpointAdded));
        assert_eq!(kind, "endpoint_added");
        assert_eq!(details, json!({}));
    }

    #[test]
    fn endpoint_removed_maps_was_deprecated() {
        let (kind, details) = contract(&record(ChangeKind::EndpointRemoved {
            was_deprecated: true,
        }));
        assert_eq!(kind, "endpoint_removed");
        assert_eq!(details, json!({ "was_deprecated": true }));
    }

    #[test]
    fn endpoint_moved_maps_origin_rule_and_differing_operation_ids() {
        let moved = |old: &str, new: &str| ChangeKind::EndpointMoved {
            from: EndpointRef {
                method: "GET".into(),
                path: "/v1/widgets".into(),
                surface: crate::models::OperationSurface::Path,
            },
            matched_by: crate::diff::MoveRule::VersionSegment,
            old_operation_id: Some(old.into()),
            new_operation_id: Some(new.into()),
        };
        let (kind, details) = contract(&record(moved("list", "list")));
        assert_eq!(kind, "endpoint_moved");
        assert_eq!(
            details,
            json!({"old_method": "GET", "old_path": "/v1/widgets", "matched_by": "version_segment"})
        );
        let (_, details) = contract(&record(moved("list", "export")));
        assert_eq!(details["old_operation_id"], "list");
        assert_eq!(details["new_operation_id"], "export");
    }

    #[test]
    fn parameter_added_maps_name_location_required() {
        let (kind, details) = contract(&record(ChangeKind::ParameterAdded {
            name: "limit".into(),
            location: "query".into(),
            required: false,
        }));
        assert_eq!(kind, "parameter_added");
        assert_eq!(
            details,
            json!({ "name": "limit", "location": "query", "required": false })
        );
    }

    #[test]
    fn parameter_removed_maps_name_location() {
        let (kind, details) = contract(&record(ChangeKind::ParameterRemoved {
            name: "limit".into(),
            location: "query".into(),
        }));
        assert_eq!(kind, "parameter_removed");
        assert_eq!(details, json!({ "name": "limit", "location": "query" }));
    }

    #[test]
    fn parameter_required_changed_maps_now_required() {
        let (kind, details) = contract(&record(ChangeKind::ParameterRequiredChanged {
            name: "fields".into(),
            location: "query".into(),
            now_required: true,
        }));
        assert_eq!(kind, "parameter_required_changed");
        assert_eq!(
            details,
            json!({ "name": "fields", "location": "query", "now_required": true })
        );
    }

    #[test]
    fn parameter_location_changed_maps_locations() {
        let (kind, details) = contract(&record(ChangeKind::ParameterLocationChanged {
            name: "X-Trace".into(),
            old_location: "header".into(),
            new_location: "query".into(),
        }));
        assert_eq!(kind, "parameter_location_changed");
        assert_eq!(
            details,
            json!({ "name": "X-Trace", "old_location": "header", "new_location": "query" })
        );
    }

    #[test]
    fn parameter_schema_changed_maps_nested_schema_change() {
        let (kind, details) = contract(&record(ChangeKind::ParameterSchemaChanged {
            name: "limit".into(),
            location: "query".into(),
            change: value_change(
                "/type",
                ValueChangeKind::Changed {
                    old: json!("integer"),
                    new: json!("string"),
                },
            ),
            fail_closed: None,
        }));
        assert_eq!(kind, "parameter_schema_changed");
        assert_eq!(
            details,
            json!({
                "name": "limit",
                "location": "query",
                "schema_change": {
                    "pointer": "/type",
                    "target": "type",
                    "member": null,
                    "operation": "changed",
                    "before": { "present": true, "value": "integer" },
                    "after": { "present": true, "value": "string" }
                }
            })
        );
    }

    #[test]
    fn response_added_maps_status() {
        let (kind, details) = contract(&record(ChangeKind::ResponseAdded {
            status: "404".into(),
        }));
        assert_eq!(kind, "response_added");
        assert_eq!(details, json!({ "status": "404" }));
    }

    #[test]
    fn response_removed_maps_status() {
        let (kind, details) = contract(&record(ChangeKind::ResponseRemoved {
            status: "default".into(),
        }));
        assert_eq!(kind, "response_removed");
        assert_eq!(details, json!({ "status": "default" }));
    }

    #[test]
    fn operation_id_changed_maps_nullable_old_and_new() {
        let (kind, details) = contract(&record(ChangeKind::OperationIdChanged {
            old: Some("listWidgets".into()),
            new: None,
        }));
        assert_eq!(kind, "operation_id_changed");
        assert_eq!(details, json!({ "old": "listWidgets", "new": null }));
    }

    #[test]
    fn deprecated_changed_maps_now() {
        let (kind, details) = contract(&record(ChangeKind::DeprecatedChanged { now: true }));
        assert_eq!(kind, "deprecated_changed");
        assert_eq!(details, json!({ "now": true }));
    }

    #[test]
    fn request_schema_changed_maps_schema_change() {
        let (kind, details) = contract(&record(ChangeKind::RequestSchemaChanged {
            media_type: None,
            change: value_change(
                "/properties/weight/format",
                ValueChangeKind::Changed {
                    old: json!("float"),
                    new: json!("double"),
                },
            ),
            fail_closed: None,
        }));
        assert_eq!(kind, "request_schema_changed");
        assert_eq!(
            details,
            json!({
                "schema_change": {
                    "pointer": "/properties/weight/format",
                    "target": "other",
                    "member": null,
                    "operation": "changed",
                    "before": { "present": true, "value": "float" },
                    "after": { "present": true, "value": "double" }
                }
            })
        );
    }

    #[test]
    fn response_schema_changed_maps_status_and_schema_change() {
        let (kind, details) = contract(&record(ChangeKind::ResponseSchemaChanged {
            media_type: None,
            status: "200".into(),
            change: value_change(
                "/properties/pricing",
                ValueChangeKind::Added(json!({ "type": "number" })),
            ),
            fail_closed: None,
        }));
        assert_eq!(kind, "response_schema_changed");
        assert_eq!(
            details,
            json!({
                "status": "200",
                "schema_change": {
                    "pointer": "/properties/pricing",
                    "target": "property",
                    "member": "pricing",
                    "operation": "added",
                    "before": { "present": false },
                    "after": { "present": true, "value": { "type": "number" } }
                }
            })
        );
    }

    // ── presence encoding ───────────────────────────────────────────────────

    #[test]
    fn explicit_null_value_is_present_elsewhere_but_absent_at_root() {
        // `default: null` → `default: "x"`: the null before-value is real.
        let change = value_change(
            "/properties/token/default",
            ValueChangeKind::Changed {
                old: Value::Null,
                new: json!("none"),
            },
        );
        let rendered = json!(json_schema_change(&change));
        assert_eq!(
            rendered["before"],
            json!({ "present": true, "value": null })
        );
        assert_eq!(
            rendered["after"],
            json!({ "present": true, "value": "none" })
        );
        assert_eq!(rendered["operation"], json!("changed"));

        // At the root pointer the same Null means "no schema": absent.
        let appeared = value_change(
            "",
            ValueChangeKind::Changed {
                old: Value::Null,
                new: json!({ "type": "integer" }),
            },
        );
        let rendered = json!(json_schema_change(&appeared));
        assert_eq!(rendered["before"], json!({ "present": false }));
        assert_eq!(
            rendered["after"],
            json!({ "present": true, "value": { "type": "integer" } })
        );
        // …and the operation flips to `added`.
        assert_eq!(rendered["operation"], json!("added"));

        let vanished = value_change(
            "",
            ValueChangeKind::Changed {
                old: json!({ "type": "integer" }),
                new: Value::Null,
            },
        );
        let rendered = json!(json_schema_change(&vanished));
        assert_eq!(
            rendered["before"],
            json!({ "present": true, "value": { "type": "integer" } })
        );
        assert_eq!(rendered["after"], json!({ "present": false }));
        assert_eq!(rendered["operation"], json!("removed"));
    }

    #[test]
    fn added_and_removed_sides_encode_absence() {
        let added = value_change("/properties/pricing", ValueChangeKind::Added(json!(1)));
        let rendered = json!(json_schema_change(&added));
        assert_eq!(rendered["before"], json!({ "present": false }));
        assert_eq!(rendered["after"], json!({ "present": true, "value": 1 }));

        let removed = value_change("/properties/pricing", ValueChangeKind::Removed(json!(1)));
        let rendered = json!(json_schema_change(&removed));
        assert_eq!(rendered["before"], json!({ "present": true, "value": 1 }));
        assert_eq!(rendered["after"], json!({ "present": false }));
    }

    #[test]
    fn enum_member_gaining_null_keeps_operation() {
        // `enum: [null]` → `enum: [null, "custom"]`: the new member is an
        // addition; the *value* "custom" is a string, and the existing null
        // member is untouched (no record for it).
        let added = value_change("/enum/custom", ValueChangeKind::Added(json!("custom")));
        let rendered = json!(json_schema_change(&added));
        assert_eq!(rendered["target"], json!("enum_member"));
        assert_eq!(rendered["member"], json!("custom"));
        assert_eq!(rendered["operation"], json!("added"));
        assert_eq!(rendered["before"], json!({ "present": false }));

        // A *changed* null member value away from the root stays present.
        let changed = value_change(
            "/enum/0",
            ValueChangeKind::Changed {
                old: Value::Null,
                new: json!("none"),
            },
        );
        let rendered = json!(json_schema_change(&changed));
        assert_eq!(
            rendered["before"],
            json!({ "present": true, "value": null })
        );
    }

    // ── target/member classification ────────────────────────────────────────

    #[test]
    fn target_distinguishes_property_named_type_from_type_keyword() {
        // A property called "type" is a property …
        let change = value_change("/properties/type", ValueChangeKind::Added(json!({})));
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("property"));
        assert_eq!(rendered["member"], json!("type"));

        // … while the keyword is `type`.
        let change = value_change(
            "/type",
            ValueChangeKind::Changed {
                old: json!("string"),
                new: json!("integer"),
            },
        );
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("type"));
        assert_eq!(rendered["member"], Value::Null);
    }

    #[test]
    fn target_resolves_required_enum_and_other_keywords() {
        let change = value_change("/required/x", ValueChangeKind::Added(json!("x")));
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("required_member"));
        assert_eq!(rendered["member"], json!("x"));

        let change = value_change("/enum/z", ValueChangeKind::Added(json!("z")));
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("enum_member"));
        assert_eq!(rendered["member"], json!("z"));

        // A pointer token is decoded before it becomes `member`.
        let change = value_change("/properties/a~1b", ValueChangeKind::Added(json!({})));
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("property"));
        assert_eq!(rendered["member"], json!("a/b"));

        let change = value_change(
            "/additionalProperties",
            ValueChangeKind::Removed(json!(false)),
        );
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("additional_properties"));
        assert_eq!(rendered["member"], Value::Null);

        let change = value_change("/nullable", ValueChangeKind::Removed(json!(true)));
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("nullable"));

        let change = value_change(
            "/format",
            ValueChangeKind::Changed {
                old: json!("float"),
                new: json!("double"),
            },
        );
        let rendered = json!(json_schema_change(&change));
        assert_eq!(rendered["target"], json!("other"));
        assert_eq!(rendered["member"], Value::Null);
    }

    // ── canonical JSON and identity ─────────────────────────────────────────

    #[test]
    fn canonical_json_sorts_object_keys_recursively_but_keeps_array_order() {
        let value = json!({
            "b": 1,
            "a": { "d": [json!({ "z": 1, "y": 2 }), "x"], "c": 3 },
        });
        assert_eq!(
            canonical_json(&value),
            r#"{"a":{"c":3,"d":[{"y":2,"z":1},"x"]},"b":1}"#
        );
        // Scalars pass through serde_json's compact form.
        assert_eq!(canonical_json(&json!("x")), r#""x""#);
        assert_eq!(canonical_json(&Value::Null), "null");
        assert_eq!(canonical_json(&json!(true)), "true");
        assert_eq!(canonical_json(&json!(1.5)), "1.5");
    }

    #[test]
    fn change_id_is_sha256_of_canonical_identity() {
        // Pinned independently (sha256sum of the canonical bytes below).
        let change = record(ChangeKind::EndpointAdded);
        let canonical = r#"{"details":{},"endpoint":{"method":"GET","path":"/widgets"},"kind":"endpoint_added","v":1}"#;
        let expected = format!("vc1_{}", sha256_hex(canonical.as_bytes()));
        assert_eq!(change.id, expected);
    }

    #[test]
    fn change_id_ignores_severity() {
        // Severity is not part of the hash input: two records differing only
        // in severity must have the same ID, so a future change to the
        // severity rule table cannot rewrite history.
        let with_breaking = JsonChange {
            id: String::new(),
            endpoint: JsonEndpoint {
                method: "GET".to_string(),
                path: "/widgets".to_string(),
            },
            kind: JsonChangeKind::EndpointAdded,
            details: JsonDetails(Arc::default()),
            severity: JsonSeverity::Breaking,
            accepted: false,
            accept_reason: None,
        };
        let mut with_review = JsonChange {
            id: String::new(),
            endpoint: with_breaking.endpoint.clone(),
            kind: JsonChangeKind::EndpointAdded,
            details: JsonDetails(Arc::default()),
            severity: JsonSeverity::Review,
            accepted: false,
            accept_reason: None,
        };
        assert_eq!(change_id(&with_breaking), change_id(&with_review));

        // The endpoint, by contrast, IS hashed.
        with_review.endpoint.path = "/elsewhere".to_string();
        assert_ne!(change_id(&with_breaking), change_id(&with_review));

        // And the record constructor produces the same ID it would hash.
        let built = record(ChangeKind::EndpointAdded);
        assert_eq!(built.id, change_id(&built));
    }

    #[test]
    fn different_details_give_different_ids() {
        let a = record(ChangeKind::ResponseSchemaChanged {
            media_type: None,
            status: "200".into(),
            change: value_change(
                "/properties/price/type",
                ValueChangeKind::Changed {
                    old: json!("string"),
                    new: json!("integer"),
                },
            ),
            fail_closed: None,
        });
        let b = record(ChangeKind::ResponseSchemaChanged {
            media_type: None,
            status: "200".into(),
            change: value_change(
                "/properties/price/type",
                ValueChangeKind::Changed {
                    old: json!("string"),
                    new: json!("boolean"),
                },
            ),
            fail_closed: None,
        });
        assert_ne!(a.id, b.id);
    }

    /// The streamed hash is the hash of `canonical_json` (#196): keys sorted
    /// at every depth, arrays kept in order, strings escaped and numbers
    /// written exactly as `canonical_json` writes them.
    #[test]
    fn canonical_object_hash_is_the_hash_of_canonical_json() {
        let details = json!({
            "z": [json!({"b": 1, "a": [2, 1.5, -3, null]}), "x"],
            "pointer": "/properties/a~1b/\u{e9}/\"q\"\n\t\u{1}",
            "a": {"y": true, "x": {"d": {}, "c": []}},
            "big": u64::MAX,
            "neg": i64::MIN,
            "f": 1e300,
        });
        let kind = json!("constraint_changed");
        let expected = sha256_hex(
            canonical_json(
                &json!({"v": 2, "subject": "ve2_s\u{2028}", "kind": kind, "details": details}),
            )
            .as_bytes(),
        );
        assert_eq!(
            canonical_object_sha256_hex(&[
                ("details", CanonicalField::Value(&details)),
                ("kind", CanonicalField::Value(&kind)),
                ("subject", CanonicalField::Str("ve2_s\u{2028}")),
                ("v", CanonicalField::U64(2)),
            ]),
            expected
        );
        assert_eq!(
            canonical_object_sha256_hex(&[]),
            sha256_hex(canonical_json(&json!({})).as_bytes())
        );
    }

    #[test]
    fn sha256_hex_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn to_json_summary_matches_specdiff_counts() {
        let diff = crate::diff::diff(
            &crate::parser::parse_openapi("tests/fixtures/diff_old_oas3.json").unwrap(),
            &crate::parser::parse_openapi("tests/fixtures/diff_new_oas3.json").unwrap(),
        );
        let document = to_json(
            &diff,
            None,
            "a".repeat(64).as_str(),
            "b".repeat(64).as_str(),
        );
        assert_eq!(document.schema_version, 1);
        assert_eq!(document.generator.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(document.summary.endpoints_added, diff.endpoints_added());
        assert_eq!(document.summary.endpoints_removed, diff.endpoints_removed());
        assert_eq!(document.summary.endpoints_changed, diff.endpoints_changed());
        // Severity counts count records: a shared-component change has one
        // record per affected use (#181).
        let records = |level: JsonSeverity| {
            document
                .changes
                .iter()
                .filter(|c| c.severity == level)
                .count()
        };
        assert_eq!(document.summary.breaking, records(JsonSeverity::Breaking));
        assert_eq!(
            document.summary.non_breaking,
            records(JsonSeverity::NonBreaking)
        );
        assert_eq!(document.summary.review, records(JsonSeverity::Review));
        assert_eq!(document.summary.breaking, diff.count(Severity::Breaking));
        assert_eq!(
            (
                document.summary.non_breaking,
                diff.count(Severity::NonBreaking)
            ),
            (8, 4)
        );
        // `Widget` gained `pricing` (+ required) behind three responses.
        assert_eq!(document.changes.len(), diff.changes.len() + 4);
        // Order follows SpecDiff::changes, and IDs are unique in the document.
        let mut ids: Vec<&str> = document.changes.iter().map(|c| c.id.as_str()).collect();
        let expected_order: Vec<String> = diff
            .changes
            .iter()
            .flat_map(|change| json_records(change, &mut SharedDetails::default()))
            .map(|record| record.id)
            .collect();
        let actual_order: Vec<String> = document.changes.iter().map(|c| c.id.clone()).collect();
        assert_eq!(actual_order, expected_order);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), document.changes.len(), "IDs must be unique");
        // deltas stays omitted without --report.
        assert!(document.deltas.is_none());
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn json_change_kind_as_str_matches_serde() {
        for kind in [
            JsonChangeKind::EndpointAdded,
            JsonChangeKind::EndpointRemoved,
            JsonChangeKind::EndpointMoved,
            JsonChangeKind::ParameterAdded,
            JsonChangeKind::ParameterRemoved,
            JsonChangeKind::ParameterRequiredChanged,
            JsonChangeKind::ParameterLocationChanged,
            JsonChangeKind::ParameterSchemaChanged,
            JsonChangeKind::ResponseAdded,
            JsonChangeKind::ResponseRemoved,
            JsonChangeKind::OperationIdChanged,
            JsonChangeKind::DeprecatedChanged,
            JsonChangeKind::RequestSchemaChanged,
            JsonChangeKind::ResponseSchemaChanged,
            JsonChangeKind::RequestMediaTypeAdded,
            JsonChangeKind::RequestMediaTypeRemoved,
            JsonChangeKind::ResponseMediaTypeAdded,
            JsonChangeKind::ResponseMediaTypeRemoved,
        ] {
            assert_eq!(
                serde_json::to_value(&kind).unwrap().as_str().unwrap(),
                kind.as_str()
            );
        }
    }
}
