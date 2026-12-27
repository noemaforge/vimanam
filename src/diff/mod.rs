//! `vimanam diff <OLD> <NEW>`: compares two versions of a spec and reports
//! what changed, classified as breaking, non-breaking or needing review.
//!
//! [`diff`] derives a data-only [`SpecDiff`] from two intermediate
//! representations; [`severity`] classifies each [`Change`]; [`write_diff`]
//! renders the result as Markdown. Keeping the three apart lets the rule table
//! be unit-tested row by row and lets another front end reuse the data.
//!
//! # What is compared
//!
//! Endpoints are matched by `(METHOD, path)`, parameters by `(name, in)` and
//! responses by status code. Parameter, request and response schemas are
//! canonicalised (`canonicalize_schema_value`) and compared by a generic JSON
//! differ (`diff_values`) that reports field-level changes as JSON pointers.
//!
//! `$ref` targets are compared as **edges** (#181, the `components` module):
//! where both sides of a schema reference a component at the same position,
//! that `(old component, new component)` pair is compared once for the whole
//! diff instead of being inlined at every position that reaches it, and a
//! change inside it is one [`ChangeKind::ComponentSchemaChanged`] per usage
//! direction, listing every parameter, body and response that reaches the
//! pair. So an operation whose object is byte-identical in both specs is still
//! listed when the `Widget` it points at gained a required property, and a
//! change under a densely cross-linked graph is reported once rather than once
//! per reference path. A reference met by an inline object on the other side
//! is expanded in place, so moving a schema between inline and referenced form
//! is an ordinary change of that operation; a schema without references is
//! compared exactly as before. Keys beside a `$ref` (other than annotations)
//! overlay its target: they are compared at the reference, and a target
//! change under one is not listed for that use. A reference retargeted to a
//! differently named component is always a Review `/$ref` change.
//!
//! The members of `allOf`, `anyOf` and `oneOf` have no order, so they are paired
//! before they are compared (#283, the `align` module): the same schema, then a
//! reference to the same component, then the same discriminating value or title,
//! then by position among what is left. A pair is reported at the member's index
//! in the new list, and a member without a partner is one change, at its index on
//! the side that has it. A schema that became one member of a union is compared
//! with that member, at the member's pointer, and the other members were added; one
//! that was a member of a union is compared at its own pointer, and the other
//! members were removed (#281). With [`diff`]
//! a path-template rename (`/pets/{id}` → `/pets/{petId}`) appears as a
//! removal plus an addition; [`diff_with`] and [`EndpointMatching::Moves`]
//! pair it when the operationId is unique across both specs.
//!
//! # Media types
//!
//! A request body and a response may declare several media types
//! (`content` keys, #154). The two sides of one body, or of one response
//! status present in both specs, are compared **media type by media type**,
//! matched by `media_key`: the type, subtype and parameter names
//! case-insensitively and without whitespace around `;` (RFC 9110 §8.3.1),
//! parameter values and wildcards exactly (`application/json` and
//! `application/json; charset=utf-8` are two media types, `*/*` matches only
//! `*/*`, and a respelling such as `Application/JSON` is no change). Each
//! media type both sides declare is compared as its own schema use, with
//! `media_type` (as the old side writes it) set on its changes and uses, and
//! a media type one side lacks is a
//! [`ChangeKind::RequestMediaTypeRemoved`]/`Added` or
//! [`ChangeKind::ResponseMediaTypeRemoved`]/`Added` change. Removing one is
//! Breaking (a client that sends it, or negotiates it with `Accept`, fails);
//! adding one is Non-breaking.
//!
//! The one schema of each side is compared instead, as before #154 (the
//! first body, or a response's first media type with a schema, see
//! `response_schema`), with `media_type: None`, when:
//!
//! * each side has exactly one media type, and it is the same one (so a spec
//!   whose bodies and responses keep their one media type reports exactly
//!   what it reported before);
//! * a side has none (a response that gained or lost its whole body is one
//!   root change);
//! * a side names no media type: Swagger 2, whose body parameter and
//!   response `schema` are not keyed by media type (`consumes`/`produces`
//!   are not compared), so a 2.0 → 3.x migration still compares schemas.
//!
//! Media types are visited in spec order (`IndexMap`): old order for matched
//! and removed ones, then new order for added ones.
//!
//! # Security requirements
//!
//! Each operation's effective requirement (its own `security`, else the
//! document's) is compared as alternatives of schemes with scopes, by what a
//! caller has to send for them, so one [`ChangeKind::SecurityChanged`] covers
//! a changed requirement and a changed definition of a scheme it uses, and a
//! reordered requirement is no change. A scheme's name is its identity, and
//! only an unambiguous rename of an identical definition is no change either (#280,
//! the `security` module). A document-level change is reported on the operations
//! that inherit it. An added or removed operation has no security change.
//!
//! # Moved operations
//!
//! [`diff`] matches by exact `(METHOD, path)` only. [`diff_with`] with
//! [`EndpointMatching::Moves`] then pairs the leftover removed and added
//! operations of the same method, first by `operationId`, then by path
//! equality after replacing whole `v<digits>` segments (`/api/v1/items` ↔
//! `/api/v2/items`; `/v1beta` is not a version segment). A key pairs only when
//! it is unique across the whole old and the whole new document, so pairings
//! are one-to-one; ambiguity keeps the removal and addition. A pair yields [`ChangeKind::EndpointMoved`]
//! followed by the ordinary changes inside the operation, all attributed to
//! the new endpoint.
//!
//! # Determinism
//!
//! Changes are emitted in old-spec order (old endpoints first, then endpoints
//! only the new spec has, each in its spec's order; a moved operation sits at
//! its old position), then the shared-component changes in old-spec component
//! order (then new-only components), and the canonical schema
//! values have sorted keys, so the same pair of specs always produces
//! byte-identical output.

pub(crate) mod align;
mod body;
pub(crate) mod bounds;
mod components;
pub(crate) use components::ComponentReach;
#[cfg(feature = "openapi")]
pub(crate) use components::weight_of;
mod deltas;
mod extensions;
#[cfg(test)]
mod formal_oracle;
pub mod json;
mod media;
mod operations;
mod references;
mod render;
mod responses;
mod security;
#[cfg(all(test, feature = "openapi"))]
mod security_rows;
mod severity;
#[cfg(all(test, feature = "openapi"))]
pub(crate) mod shared_pair;
#[cfg(all(test, feature = "openapi"))]
mod shared_pair_tests;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;
mod unparsed;
mod value;

pub use deltas::{Deltas, compute_deltas};
#[cfg(feature = "cli")]
pub(crate) use extensions::exclude_extensions_in_place;
pub use extensions::{ExtensionFilter, exclude_extensions, exclude_extensions_pair};
#[cfg(feature = "cli")]
pub(crate) use extensions::{
    UsageCache, exclude_extensions_cached, exclude_extensions_pair_cached,
    exclude_extensions_pair_in_place,
};
#[cfg(test)]
pub(crate) use media::media_key;
#[cfg(feature = "openapi")]
pub(crate) use media::{media_body_pairs, media_response_pairs};
pub(crate) use operations::value_changes;
// `--removal-policy` (and its tests) read the version rule without the
// `openapi` feature.
#[cfg(any(feature = "cli", test))]
pub(crate) use operations::version_normalized_path;
#[cfg_attr(
    not(any(feature = "protobuf", feature = "graphql")),
    allow(unused_imports)
)]
pub(crate) use render::write_accepted_changes;
pub use render::write_diff;
#[cfg(feature = "cli")]
pub(crate) use render::{
    SECURITY_LIMIT, accepted_severity_label, use_label, write_diff_v2, write_removal_policy_diff,
};
pub(crate) use security::describe_security_change;
pub use security::{Acceptance, EffectiveRequirement, SecurityChange, UnresolvedSecurityScheme};
pub use severity::severity;
pub(crate) use severity::{overlap_matters, siblings_matter};
pub use unparsed::UnparsedDefinition;
#[cfg_attr(not(feature = "cli"), allow(unused_imports))]
pub(crate) use unparsed::input_warning_message;
#[cfg(test)]
pub(crate) use value::under_not;
pub use value::{Evidence, ValueChange, ValueChangeKind};
pub(crate) use value::{
    Location, RespelledRule, diff_set_member, diff_values, is_never_object, locate,
    plain_root_keywords, pointer_of, schema_position, set_member_rewritten, values_equal,
};
#[cfg(feature = "openapi")]
pub(crate) use value::{diff_opaque_values, encode_json_pointer_token, is_schema_position};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexSet;

use crate::models::{ApiDocumentation, Endpoint, OperationSurface};
pub use crate::report::EndpointRef;
use crate::resolve::PairResolver;
use components::Components;
use operations::{EndpointMove, diff_endpoint, endpoint_moves};
use security::{Security, Sides};
use unparsed::unparsed_definitions;

// ── changes ─────────────────────────────────────────────────────────────────

/// How a change affects existing clients of the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Existing clients can break: something they rely on went away or became
    /// stricter.
    Breaking,
    /// Purely additive or relaxing; existing clients keep working.
    NonBreaking,
    /// The shape changed in a way whose impact depends on usage (a `format`, a
    /// bound, a composition variant); a human should look. Never trips
    /// `--fail-on-breaking`.
    Review,
}

/// One difference between the two specs, attributed to an endpoint.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// The HTTP operation to which this change is attributed.
    pub endpoint: EndpointRef,
    /// The concrete difference or operation applied at this location.
    pub kind: ChangeKind,
}

/// The kind of contract difference. Future versions may add variants.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ChangeKind {
    /// An operation exists only in the new spec.
    EndpointAdded,
    /// An operation from the old spec was removed.
    EndpointRemoved {
        /// Whether the removed endpoint was already deprecated.
        was_deprecated: bool,
    },
    /// An operation moved to a new path (reported only by [`diff_with`] with
    /// [`EndpointMatching::Moves`]). The change's `endpoint` is the new one;
    /// callers of `from` break.
    EndpointMoved {
        /// The old-spec method and path.
        from: EndpointRef,
        /// The rule that paired the two operations.
        matched_by: MoveRule,
        /// The old operationId.
        old_operation_id: Option<String>,
        /// The new operationId.
        new_operation_id: Option<String>,
    },
    /// A parameter was added to a surviving operation.
    ParameterAdded {
        /// The declared name.
        name: String,
        /// Parameter location such as `path`, `query`, `header`, or `body`.
        location: String,
        /// Whether clients must supply this parameter.
        required: bool,
    },
    /// A parameter was removed from a surviving operation.
    ParameterRemoved {
        /// The declared name.
        name: String,
        /// Parameter location such as `path`, `query`, `header`, or `body`.
        location: String,
    },
    /// A parameter changed between optional and required.
    ParameterRequiredChanged {
        /// The declared name.
        name: String,
        /// Parameter location such as `path`, `query`, `header`, or `body`.
        location: String,
        /// Whether the parameter is required in the new spec.
        now_required: bool,
    },
    /// A parameter that disappeared from one location and reappeared, under the
    /// same name, in another (detected only when the name is unambiguous on
    /// both sides).
    ParameterLocationChanged {
        /// The declared name.
        name: String,
        /// Parameter location in the old spec.
        old_location: String,
        /// Parameter location in the new spec.
        new_location: String,
    },
    /// A parameter schema has a field-level change.
    ParameterSchemaChanged {
        /// The declared name.
        name: String,
        /// Parameter location such as `path`, `query`, `header`, or `body`.
        location: String,
        /// The field-level change in the resolved, canonicalized schema.
        change: ValueChange,
        /// Why the change fails closed, if it does ([`FailClosed`]).
        fail_closed: Option<FailClosed>,
    },
    /// A response status was added.
    ResponseAdded {
        /// Response status code exactly as declared, including `default`.
        status: String,
    },
    /// A response status was removed.
    ResponseRemoved {
        /// Response status code exactly as declared, including `default`.
        status: String,
    },
    /// An operationId changed, appeared, or disappeared.
    OperationIdChanged {
        /// The value or count in the old spec.
        old: Option<String>,
        /// The value or count in the new spec.
        new: Option<String>,
    },
    /// An operation changed its deprecation flag.
    DeprecatedChanged {
        /// Whether the endpoint is deprecated in the new spec.
        now: bool,
    },
    /// What a caller has to send to be authorized changed (#280): the
    /// effective `security` of the operation, or the definition of a scheme
    /// it uses (see the module docs, "Security requirements").
    SecurityChanged {
        /// The change, shared by the operations with the same two requirements.
        change: Arc<SecurityChange>,
        /// Whether this is a webhook and either requirement is the document's,
        /// not the operation's own.
        inherited: bool,
    },
    /// A field-level change in the resolved request body schema.
    RequestSchemaChanged {
        /// The media type whose schema changed, when the body is compared
        /// media type by media type (see the module docs, "Media types");
        /// `None` when its one schema per side is compared.
        media_type: Option<String>,
        /// The field-level change in the resolved, canonicalized schema.
        change: ValueChange,
        /// Why the change fails closed, if it does ([`FailClosed`]).
        fail_closed: Option<FailClosed>,
    },
    /// A field-level change in the resolved schema of one response.
    ResponseSchemaChanged {
        /// Response status code exactly as declared, including `default`.
        status: String,
        /// The media type whose schema changed, when the response is
        /// compared media type by media type (see the module docs, "Media
        /// types"); `None` when its one schema per side is compared.
        media_type: Option<String>,
        /// The field-level change in the resolved, canonicalized schema.
        change: ValueChange,
        /// Why the change fails closed, if it does ([`FailClosed`]).
        fail_closed: Option<FailClosed>,
    },
    /// A request body accepts a media type it did not (#154).
    RequestMediaTypeAdded {
        /// The `requestBody.content` key, exactly as declared.
        media_type: String,
    },
    /// A request body no longer accepts a media type (#154).
    RequestMediaTypeRemoved {
        /// The `requestBody.content` key, exactly as declared.
        media_type: String,
    },
    /// A response offers a media type it did not (#154).
    ResponseMediaTypeAdded {
        /// Response status code exactly as declared, including `default`.
        status: String,
        /// The response `content` key, exactly as declared.
        media_type: String,
    },
    /// A response no longer offers a media type (#154).
    ResponseMediaTypeRemoved {
        /// Response status code exactly as declared, including `default`.
        status: String,
        /// The response `content` key, exactly as declared.
        media_type: String,
    },
    /// A field-level change inside a shared component (a `$ref` target),
    /// reported once per usage direction instead of once per operation or
    /// reference path (#181). The change's `endpoint` is the first entry of
    /// `uses`; identity is the component, the pointer and the direction.
    ComponentSchemaChanged {
        /// The old and new component compared (the same name unless a
        /// reference was retargeted).
        component: ComponentRef,
        /// Whether `uses` send (request) or receive (response) the
        /// component; it selects the severity rule table.
        direction: Direction,
        /// The field-level change; its pointer is relative to the component.
        change: ValueChange,
        /// Whether `uses` reach the component through a `not` keyword. `not`
        /// reverses every compatibility direction, so such a record is
        /// Review; uses that reach it plainly are a separate record.
        negated: bool,
        /// Why the change fails closed, if it does ([`FailClosed`]): a side
        /// of the pair is a `definitions` entry that does not deserialise, or
        /// the change is beneath a cut or unparsed one-sided expansion in the
        /// pair's comparison. Never set on the `/$ref` retarget record.
        fail_closed: Option<FailClosed>,
        /// Every parameter, request body or response of this direction that
        /// reaches the component, directly or through other components, in
        /// report order.
        uses: Vec<SchemaUse>,
    },
}

/// Why a change fails closed: the comparison could not see that part of the
/// contract properly. A schema change the rule table leaves to review is
/// Breaking instead and `--fail-on-breaking` trips (Severity.lean's
/// `failClosed`). Breaking and Non-breaking verdicts stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FailClosed {
    /// Inside a `definitions` entry that does not deserialise as a schema,
    /// compared as written (#188).
    UnparsedDefinition,
    /// At or beneath a one-sided `$ref` that was not expanded because the
    /// walk reached its expansion budget or the chain cap (#187), so it was
    /// compared as written; or a value outside the schema grammar (`if`,
    /// `$defs`, a `const`, ...) whose references take too many values to
    /// expand. That value is reported as one change without being compared, so
    /// its two sides can be written the same.
    ExpansionCut,
    /// A security requirement with too many schemes and scopes to compare. It
    /// counts as one that no caller of the other side meets.
    RequirementLimit,
}

impl FailClosed {
    /// The reason's snake-case name, as JSON details and v2 native kinds
    /// spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            FailClosed::UnparsedDefinition => "unparsed_definition",
            FailClosed::ExpansionCut => "expansion_cut",
            FailClosed::RequirementLimit => "requirement_limit",
        }
    }

    /// The v2 native kind of a change that fails closed for this reason.
    pub fn native_kind(self) -> &'static str {
        match self {
            FailClosed::UnparsedDefinition => "unparsed_definition_changed",
            FailClosed::ExpansionCut => "expansion_cut",
            FailClosed::RequirementLimit => "security_changed",
        }
    }
}

/// Why a schema or security change fails closed, if it does; `None` for other
/// kinds.
pub fn fail_closed_of(kind: &ChangeKind) -> Option<FailClosed> {
    match kind {
        ChangeKind::ParameterSchemaChanged { fail_closed, .. }
        | ChangeKind::RequestSchemaChanged { fail_closed, .. }
        | ChangeKind::ResponseSchemaChanged { fail_closed, .. }
        | ChangeKind::ComponentSchemaChanged { fail_closed, .. } => *fail_closed,
        ChangeKind::SecurityChanged { change, .. } => {
            change.limited.then_some(FailClosed::RequirementLimit)
        }
        _ => None,
    }
}

/// The pair of components a shared-component change was found in: each
/// `(old, new)` pair of `$ref` targets is compared once.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ComponentRef {
    /// Component name in the old spec (`#/components/schemas/<old>` or
    /// `#/definitions/<old>`, decoded).
    pub old: String,
    /// Component name in the new spec.
    pub new: String,
}

impl ComponentRef {
    /// Whether a reference was retargeted to a differently named component.
    pub fn renamed(&self) -> bool {
        self.old != self.new
    }
}

/// Whether a schema use is sent by the client or returned to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// Parameters and request bodies: the request rule table.
    Request,
    /// Responses: the response rule table.
    Response,
}

impl Direction {
    /// Stable lowercase name used in JSON details.
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Request => "request",
            Direction::Response => "response",
        }
    }
}

/// One operation schema that reaches a shared component.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SchemaUse {
    /// The operation, attributed like its other changes (the new endpoint of
    /// a moved operation).
    pub endpoint: EndpointRef,
    /// Which schema of the operation.
    pub location: UseLocation,
}

/// Where in an operation a schema sits.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum UseLocation {
    /// A non-body parameter.
    Parameter {
        /// The declared name.
        name: String,
        /// Parameter location such as `path`, `query` or `header`.
        location: String,
    },
    /// The request body, under its synthetic body-parameter name.
    RequestBody {
        /// The body parameter's name.
        name: String,
        /// The media type, when the body is compared media type by media
        /// type (#154); `None` when its one schema per side is compared.
        media_type: Option<String>,
    },
    /// The schema of one response.
    Response {
        /// Response status code exactly as declared, including `default`.
        status: String,
        /// The media type, when the response is compared media type by
        /// media type (#154); `None` when its one schema per side is
        /// compared.
        media_type: Option<String>,
    },
}

impl UseLocation {
    /// Request for parameters and bodies, response for responses. This is the
    /// HTTP element's direction; [`SchemaUse::direction`] is the direction the
    /// data actually travels, which a webhook swaps.
    pub fn direction(&self) -> Direction {
        match self {
            UseLocation::Parameter { .. } | UseLocation::RequestBody { .. } => Direction::Request,
            UseLocation::Response { .. } => Direction::Response,
        }
    }
}

impl SchemaUse {
    /// The direction this use carries data, which selects the severity table:
    /// parameters and bodies are requests and responses are responses — except
    /// for a webhook, whose body and parameters are written by the API provider
    /// and must be accepted by the consumer (a response), and whose responses
    /// are sent by the consumer (a request) (#167).
    pub fn direction(&self) -> Direction {
        match (self.endpoint.surface, self.location.direction()) {
            (OperationSurface::Webhook, Direction::Request) => Direction::Response,
            (OperationSurface::Webhook, Direction::Response) => Direction::Request,
            (OperationSurface::Path, direction) => direction,
        }
    }
}

/// How [`diff_with`] pairs operations across the two specs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EndpointMatching {
    /// Exact `(METHOD, path)` only; what [`diff`] uses.
    #[default]
    Exact,
    /// Exact first, then unique moves of the leftovers (see the module docs).
    Moves,
}

/// Why two operations at different paths were treated as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MoveRule {
    /// The same `operationId`, unique in each whole document.
    OperationId,
    /// Paths equal once whole `v<digits>` segments are ignored.
    VersionSegment,
}

impl MoveRule {
    /// Stable snake_case name used in JSON details.
    pub fn as_str(self) -> &'static str {
        match self {
            MoveRule::OperationId => "operation_id",
            MoveRule::VersionSegment => "version_segment",
        }
    }
}

/// The outcome of comparing two specs.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecDiff {
    /// Title declared by the old spec.
    pub old_title: String,
    /// API version declared by the old spec.
    pub old_version: String,
    /// Title declared by the new spec.
    pub new_title: String,
    /// API version declared by the new spec.
    pub new_version: String,
    /// Every change, in report order (see the module docs).
    pub changes: Vec<Change>,
    /// `definitions` entries of either spec that do not deserialise as a
    /// schema (#188), old spec first, each in document order. They were
    /// compared as written, so changes inside them are in `changes`; the
    /// report names them because the spec is invalid there.
    pub unparsed_definitions: Vec<UnparsedDefinition>,
    /// Security schemes of either spec that a compared requirement uses, but
    /// whose definition is behind a `$ref` that cannot be followed, old spec
    /// first, each in document order. A change of the definition is not in
    /// `changes`; the report names them.
    pub unresolved_security_schemes: Vec<UnresolvedSecurityScheme>,
}

impl SpecDiff {
    /// Count operations present only in the new spec.
    pub fn endpoints_added(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::EndpointAdded))
            .count()
    }

    /// Count operations present only in the old spec.
    pub fn endpoints_removed(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::EndpointRemoved { .. }))
            .count()
    }

    /// Count operations paired across a path move.
    pub fn endpoints_moved(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| matches!(change.kind, ChangeKind::EndpointMoved { .. }))
            .count()
    }

    /// Endpoints present in both specs (including moved ones) with at least
    /// one change, counting every use of a changed shared component.
    pub fn endpoints_changed(&self) -> usize {
        self.changes
            .iter()
            .filter(|change| {
                !matches!(
                    change.kind,
                    ChangeKind::EndpointAdded | ChangeKind::EndpointRemoved { .. }
                )
            })
            .flat_map(|change| match &change.kind {
                ChangeKind::ComponentSchemaChanged { uses, .. } => {
                    uses.iter().map(|use_| &use_.endpoint).collect()
                }
                _ => vec![&change.endpoint],
            })
            .collect::<IndexSet<_>>()
            .len()
    }

    /// Count changes with the requested severity.
    pub fn count(&self, level: Severity) -> usize {
        self.changes
            .iter()
            .filter(|change| severity(change) == level)
            .count()
    }

    /// Whether any change has breaking severity.
    pub fn has_breaking(&self) -> bool {
        self.changes
            .iter()
            .any(|change| severity(change) == Severity::Breaking)
    }
}

// ── structural diff ─────────────────────────────────────────────────────────

/// Compares two specs by exact `(METHOD, path)` (see the module docs for
/// identity and ordering rules).
pub fn diff(old: &ApiDocumentation, new: &ApiDocumentation) -> SpecDiff {
    diff_with(old, new, EndpointMatching::Exact)
}

/// Compares two specs with the given operation matching.
pub fn diff_with(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: EndpointMatching,
) -> SpecDiff {
    diff_with_resolver(old, new, matching, &PairResolver::for_docs(old, new))
}

/// [`diff_with`] with a caller-owned resolution cache for the same two specs,
/// so later passes over them (the v2 contract facts) reuse its work.
pub(crate) fn diff_with_resolver(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: EndpointMatching,
    resolver: &PairResolver,
) -> SpecDiff {
    diff_with_component_reach(old, new, matching, resolver, false).0
}

/// Optionally retain the reaching uses for edits that the structural differ
/// omits, such as OpenAPI descriptions.
pub(crate) fn diff_with_component_reach(
    old: &ApiDocumentation,
    new: &ApiDocumentation,
    matching: EndpointMatching,
    resolver: &PairResolver,
    retain_reach: bool,
) -> (SpecDiff, Option<ComponentReach>) {
    let mut changes = Vec::new();
    let mut components = Components::new(resolver);
    let sides = Sides::new(old, new);
    let security = Security::new(&sides);

    // Lookup tables only; iteration always follows the endpoint vectors so the
    // report order never depends on hashing.
    let new_by_key: HashMap<(&str, &str), &Endpoint> = new
        .endpoints
        .iter()
        .map(|endpoint| ((endpoint.method.as_str(), endpoint.path.as_str()), endpoint))
        .collect();
    let moves = match matching {
        EndpointMatching::Exact => Vec::new(),
        EndpointMatching::Moves => endpoint_moves(old, new),
    };
    let mut moved_from: Vec<Option<&EndpointMove>> = vec![None; old.endpoints.len()];
    let mut moved_to = vec![false; new.endpoints.len()];
    for m in &moves {
        moved_from[m.old] = Some(m);
        moved_to[m.new] = true;
    }

    for (index, old_endpoint) in old.endpoints.iter().enumerate() {
        let key = (old_endpoint.method.as_str(), old_endpoint.path.as_str());
        if let Some(new_endpoint) = new_by_key.get(&key) {
            diff_endpoint(
                old_endpoint,
                new_endpoint,
                &security,
                &mut components,
                &mut changes,
            );
        } else if let Some(pair) = moved_from[index] {
            let new_endpoint = &new.endpoints[pair.new];
            changes.push(Change {
                endpoint: EndpointRef::from(new_endpoint),
                kind: ChangeKind::EndpointMoved {
                    from: EndpointRef::from(old_endpoint),
                    matched_by: pair.rule,
                    old_operation_id: old_endpoint.operation_id.clone(),
                    new_operation_id: new_endpoint.operation_id.clone(),
                },
            });
            diff_endpoint(
                old_endpoint,
                new_endpoint,
                &security,
                &mut components,
                &mut changes,
            );
        } else {
            changes.push(Change {
                endpoint: EndpointRef::from(old_endpoint),
                kind: ChangeKind::EndpointRemoved {
                    was_deprecated: old_endpoint.deprecated,
                },
            });
        }
    }

    let old_keys: HashSet<(&str, &str)> = old
        .endpoints
        .iter()
        .map(|endpoint| (endpoint.method.as_str(), endpoint.path.as_str()))
        .collect();
    for (index, new_endpoint) in new.endpoints.iter().enumerate() {
        let key = (new_endpoint.method.as_str(), new_endpoint.path.as_str());
        if !old_keys.contains(&key) && !moved_to[index] {
            changes.push(Change {
                endpoint: EndpointRef::from(new_endpoint),
                kind: ChangeKind::EndpointAdded,
            });
        }
    }
    let (component_changes, reach) = components.finish(retain_reach);
    changes.extend(component_changes);

    let spec = SpecDiff {
        old_title: old.title.clone(),
        old_version: old.version.clone(),
        new_title: new.title.clone(),
        new_version: new.version.clone(),
        changes,
        unparsed_definitions: unparsed_definitions(old, new),
        unresolved_security_schemes: security.unresolved(),
    };
    (spec, reach)
}
