//! The severity rule table: how each kind of change affects existing clients.

use serde_json::Value;

use crate::diff::align::types_of_keyword;
use crate::diff::bounds::{Move, own_move};
use crate::diff::value::{
    Assertion, Location, assertion, class_verdicts, is_null_type, locate, under_not, writes_null,
};
use crate::diff::{
    Acceptance, Change, ChangeKind, Direction, Severity, ValueChange, ValueChangeKind,
};
use crate::models::OperationSurface;

/// Classifies a change. The rule table:
///
/// | Change | Severity |
/// |---|---|
/// | Endpoint removed | Breaking |
/// | Endpoint moved (callers of the old path break) | Breaking |
/// | Endpoint added | Non-breaking |
/// | Parameter removed | Breaking |
/// | Parameter added, required | Breaking |
/// | Parameter added, optional | Non-breaking |
/// | Parameter newly required | Breaking |
/// | Parameter made optional | Non-breaking |
/// | Parameter location changed | Breaking |
/// | Response code removed | Breaking |
/// | Response code added | Non-breaking |
/// | Request media type removed (clients sending it fail) | Breaking |
/// | Request media type added | Non-breaking |
/// | Response media type removed (clients negotiating it fail) | Breaking |
/// | Response media type added | Non-breaking |
/// | `operationId` changed (Some→Some, Some→None) | Breaking |
/// | `operationId` added (None→Some) | Non-breaking |
/// | `deprecated` flag changed either way | Non-breaking |
///
/// Security (#280), the effective requirement of an operation: its own
/// `security`, else the document's. A caller meets it through any one
/// alternative, by sending every scheme and scope of it; `{}`, an empty list
/// and no `security` at all ask for nothing.
///
/// | Change | Severity |
/// |---|---|
/// | authentication newly required; `{}` alternative removed | Breaking |
/// | alternative removed, unless another one asks for no more | Breaking |
/// | scheme, scope or 3.1 role added to an alternative, unless another one asks for no more | Breaking |
/// | `security` removed or emptied, alternative added, scheme or scope dropped | Non-breaking |
/// | alternatives, schemes or scopes reordered or repeated; alternative that asks for more than another one | not reported |
/// | another scheme in place of one, though its definition is the same | Breaking |
/// | scheme renamed with another definition (URL, `bearerFormat`, ...), or with one that is not complete | Breaking |
/// | scheme renamed while another field changed too (`description`, `x-*`, scopes that a flow offers, unknown fields) | Review |
/// | several schemes with one definition renamed, merged or split at once | Review |
/// | two schemes required together where a caller has only one that may be either | Breaking |
/// | scheme with another `type`; API key with another `in` or `name`; HTTP authentication with another `scheme` | Breaking |
/// | OAuth 2.0 flow removed or replaced by another | Breaking |
/// | OAuth 2.0 flow added | Non-breaking |
/// | authorization, device authorization or token URL of a flow changed; refresh URL changed or removed; `openIdConnectUrl` changed | Review |
/// | refresh URL added | Non-breaking |
/// | scheme of the same name declared or fully defined on one side only | Review |
/// | scheme renamed; under one name `description`, `bearerFormat`, `x-*`, a flow's list of scopes or an unknown field changed; Swagger 2 `basic` and flow names written the OpenAPI 3 way | not reported |
/// | any difference where a side has more than 512 schemes and scopes, unless the other one asks for nothing | Breaking (fails closed) |
///
/// A scheme is known by its name. It was renamed when the old name is declared
/// in the old document only and the new one in the new document only, both
/// with the same complete definition, down to `description` and extensions,
/// and no other name on either side fits by the fields that are compared.
///
/// These rows apply per alternative and compose: a change that leaves some
/// caller without an alternative is Breaking whatever else it adds. A URL
/// change is Review because the request stays the same and the documents do
/// not say whether tokens from the old URL are still accepted.
///
/// A webhook's caller is the API provider, so its rows are read with old and
/// new swapped: a consumer breaks when the provider may stop sending what it
/// checks for (authentication dropped, an alternative added), not when the
/// provider sends more. Where either requirement of a webhook is the
/// document's, a Breaking row is Review: document-level `security` describes
/// callers of the API, and nothing says that the provider's own calls follow
/// it.
///
/// Parameter and request schemas (what the client sends):
///
/// | Change | Severity |
/// |---|---|
/// | member added to `required` | Breaking |
/// | member removed from `required` | Non-breaking |
/// | `type` changed at any pointer: accepts more types | Non-breaking |
/// | `type` changed at any pointer: accepts fewer types, or others | Breaking |
/// | `type` keyword added or removed | Breaking |
/// | property removed | Breaking |
/// | property added | Non-breaking |
/// | `anyOf`/`oneOf` member added | Non-breaking |
/// | `anyOf`/`oneOf` member removed | Breaking |
/// | `allOf` member added | Breaking |
/// | `allOf` member added that only declares optional properties | Review |
/// | `allOf` member removed | Non-breaking |
/// | `allOf` member removed that declares properties | Review |
/// | `allOf` member removed whose properties or items an `unevaluated*` keyword may read | Review |
/// | `enum` member removed | Breaking |
/// | `enum` member added | Non-breaking |
/// | `enum` keyword added where none existed (narrows accepted values) | Breaking |
/// | `enum` keyword removed entirely (accepts any value) | Non-breaking |
/// | `additionalProperties` became `false` | Breaking |
/// | `nullable` became `true` | Non-breaking |
/// | `nullable` became `false` (clients sending `null` now fail) | Breaking |
/// | `nullable: false` or `additionalProperties: true` added or removed (the default either way) | Non-breaking |
/// | bound tightened (`minimum`, `maxLength`, `multipleOf`, ..., see below), or `pattern` or `uniqueItems` added | Breaking |
/// | bound loosened, or `pattern` or `uniqueItems` removed | Non-breaking |
/// | `multipleOf` changed so that neither divides the other | Breaking |
/// | bound that refuses nothing the old version accepted | Review |
/// | anything else (`format`, a changed `pattern`, `items` shape, a whole `allOf`/`oneOf`/`anyOf`, other `additionalProperties`) | Review |
///
/// Response schemas (what the client receives):
///
/// | Change | Severity |
/// |---|---|
/// | schema removed entirely (root became absent) | Breaking |
/// | property removed | Breaking |
/// | property added | Non-breaking |
/// | `type` changed at any pointer: fewer types | Non-breaking |
/// | `type` changed at any pointer: more types, or others | Breaking |
/// | `type` keyword added or removed | Breaking |
/// | `anyOf`/`oneOf` member removed | Non-breaking |
/// | `anyOf`/`oneOf` member added | Review |
/// | `anyOf`/`oneOf` member added that accepts `null`, or may, which was not accepted before | Breaking |
/// | `allOf` member added | Non-breaking |
/// | `allOf` member added whose properties or items an `unevaluated*` keyword may read | Review |
/// | `allOf` member removed | Breaking |
/// | `enum` member removed (the server returns a subset of what clients already handle) | Non-breaking |
/// | `enum` member added (strictly typed clients reject unknown values) | Review |
/// | `enum` keyword added where none existed (narrows what the server returns) | Non-breaking |
/// | `enum` keyword removed entirely (the server may return any value) | Review |
/// | member removed from `required` (consumers relied on it) | Breaking |
/// | member added to `required` | Non-breaking |
/// | `nullable` became `true` | Breaking |
/// | `nullable` became `false` | Non-breaking |
/// | `nullable: false` or `additionalProperties: true` added or removed (the default either way) | Non-breaking |
/// | bound tightened, or `pattern` or `uniqueItems` added | Non-breaking |
/// | bound loosened, or `pattern` or `uniqueItems` removed | Review |
/// | `multipleOf` changed so that neither divides the other | Review |
/// | anything else | Review |
///
/// "Became" is about the effective value: an absent `nullable` is `false`
/// (OpenAPI 3.0) and an absent `additionalProperties` is `true` (JSON
/// Schema), so writing or dropping either at that default changes nothing
/// (#184).
///
/// Types are compared as sets (#282): `integer` is part of `number`, and a name
/// that is not a JSON Schema type is Breaking either way. `format` keeps its own
/// row. Members of `allOf`, `anyOf` and `oneOf` are first paired with each other
/// (`diff::align`, #283), so these rows are about members that no member of the
/// other side matches. A schema that became one member of a union, or was one,
/// is compared with that member, and the other members were added or removed
/// (#281). An `allOf` member that constrains nothing, itself or through a `$ref`, is
/// Non-breaking either way. What a member says through references is found out when
/// the members are paired, and is part of the change ([`super::Evidence`]).
///
/// The bounds (#284) are `minimum`, `maximum`, `exclusiveMinimum`,
/// `exclusiveMaximum`, `minLength`, `maxLength`, `minItems`, `maxItems`,
/// `minProperties`, `maxProperties`, `uniqueItems`, `multipleOf` and `pattern`. What
/// is compared is the limit in force (`diff::bounds`): `minimum` and
/// `exclusiveMinimum` of one schema together, in either spelling of an exclusive
/// limit, as integers where only integers are accepted, and beside an `int32` or
/// `int64` that both versions write. A limit that stays the same is not reported,
/// whatever keyword says it, and neither is one that refuses nothing, such as
/// `minLength: 0`. A bound about a type that the schema does not accept, that
/// every value the old version lists passes, or that the old version's integer
/// `format` was already, refuses nothing ([`super::Evidence::refuses_nothing`]).
/// Beside a `$ref` the stricter of the bound there and the target's is compared. Where
/// it is not certain what else is in force there, no bound is Non-breaking
/// ([`super::Evidence::siblings_unclear`]). Where the values of a record do not say
/// what became of the limit, the record does
/// ([`super::Evidence::tightens_bound`], [`super::Evidence::loosens_bound`]).
/// Numbers are compared with all the digits that were read. A changed `multipleOf` is
/// Review where a side has more digits than are known exactly (15, but for integers).
///
/// `oneOf` refuses a value that matches two of its members. Where a member may
/// overlap another one ([`super::Evidence::may_overlap`]), what widens it can refuse
/// values and what narrows it can let new ones through, so in either table a row
/// that is Non-breaking there and not in the other one is Review: `type`, members
/// of a composition, `enum`, `const`, `required`, `nullable`, a bound and a schema
/// that accepts nothing. A `null` member that came or
/// went while the other side accepts `null` too, though a `oneOf` leaves open
/// whether it really does ([`super::Evidence::null_on_both_sides`]), is Review instead
/// of Breaking.
///
/// Any change at or beneath a `not` keyword (in either table) is Review: `not`
/// reverses every direction above, so narrowing the excluded schema widens
/// what is accepted or returned, and vice versa.
///
/// When a property is removed, the companion "removed from `required`" row for
/// the same property is not reported at all (see `value_changes`).
///
/// Shared components (`$ref` targets, #181) are compared once per `(old, new)`
/// component pair, and a change inside one is reported once per **usage
/// direction** that reaches it ([`ChangeKind::ComponentSchemaChanged`]), with
/// the reaching uses listed:
///
/// | Component reached from | Records | Severity |
/// |---|---|---|
/// | parameters or request bodies only | one, `request` | the request table |
/// | responses only | one, `response` | the response table |
/// | both | two, `request` then `response` | each its own table |
///
/// A use that reaches the component through a `not` keyword (at the use or
/// in any component on the way) gets its own record, which is Review, like
/// any change under `not`; uses reaching it plainly keep their verdict.
///
/// Only schema positions the tables read hold such uses (the root,
/// `properties`/`patternProperties` values, `allOf`/`oneOf`/`anyOf` members,
/// `items`, `additionalProperties`, `not`). A `$ref` anywhere else
/// (`default`, `const`, `enum` members, `if`/`then`/`else`, `prefixItems`,
/// `$defs`, ...) is inlined on each side and compared in place, so a change
/// there is reported at its full pointer under the use (or component) that
/// holds it, and is Review like every change at such a pointer (#186). An
/// `enum`/`required` member keeps its set rules for being added or removed as
/// written; a component change behind a member written the same on both
/// sides is reported inside it (`/enum/<member>/type`), Review, and a member
/// rewritten without changing what it resolves to (retargeted to an
/// identical component, inlined or extracted) is one Review change of the
/// member.
///
/// So a narrowed `enum` on a component shared by a request and a response is
/// a breaking request record plus a non-breaking response record, and
/// `--fail-on-breaking` fires whenever any usage is breaking.
///
/// | Component change | Severity |
/// |---|---|
/// | reference retargeted to a differently named component (`/$ref`, old and new names), even when the two have the same shape | Review |
///
/// The retarget is one record per direction for the pair, followed by the
/// pair's structural differences, if any. A `$ref` with siblings other than
/// annotations overlays them: those keys are compared at the reference with
/// their effective values, and a change in the target under one of them is
/// not listed for a use that reaches the target only through that overlay. The `not` and
/// whole-`enum` rows apply to component pointers exactly as above. A
/// component declared on one side only is compared against the literal
/// `{"$ref": ...}` the other side leaves unresolved, as before.
/// The rule table applied to one surface (#167). `severity_on(Path, c)` is
/// [`severity`] arm for arm, so no existing change's verdict moves. A webhook
/// swaps the two schema tables — its body and parameters are produced by the
/// API provider and must be accepted by the consumer, so they behave as a
/// response, and its responses as a request — and inverts the two parameter
/// requiredness rows. `ParameterRemoved` and `ParameterLocationChanged` stay
/// Breaking on both surfaces, and the media-type rows are identical in both
/// columns, so they need no surface.
pub fn severity(change: &Change) -> Severity {
    severity_on(change.endpoint.surface, change)
}

/// The rule table applied to one surface (#167). `severity_on(Path, c)` is
/// [`severity`] arm for arm, so no existing change's verdict moves. A webhook
/// swaps the two schema tables — its body and parameters are produced by the
/// API provider and must be accepted by the consumer, so they behave as a
/// response, and its responses as a request — and inverts the two parameter
/// requiredness rows. `ParameterRemoved` and `ParameterLocationChanged` stay
/// Breaking on both surfaces, and the media-type rows are identical in both
/// columns, so they need no surface.
pub(crate) fn severity_on(surface: OperationSurface, change: &Change) -> Severity {
    match &change.kind {
        ChangeKind::EndpointAdded => Severity::NonBreaking,
        ChangeKind::EndpointRemoved { .. } | ChangeKind::EndpointMoved { .. } => Severity::Breaking,
        ChangeKind::ParameterAdded { required, .. } => match surface {
            OperationSurface::Path if *required => Severity::Breaking,
            OperationSurface::Path => Severity::NonBreaking,
            OperationSurface::Webhook => Severity::NonBreaking,
        },
        ChangeKind::ParameterRemoved { .. } => Severity::Breaking,
        ChangeKind::ParameterRequiredChanged { now_required, .. } => match surface {
            OperationSurface::Path if *now_required => Severity::Breaking,
            OperationSurface::Path => Severity::NonBreaking,
            OperationSurface::Webhook if *now_required => Severity::NonBreaking,
            OperationSurface::Webhook => Severity::Breaking,
        },
        ChangeKind::ParameterLocationChanged { .. } => Severity::Breaking,
        ChangeKind::ParameterSchemaChanged {
            change,
            fail_closed,
            ..
        }
        | ChangeKind::RequestSchemaChanged {
            change,
            fail_closed,
            ..
        } => self::fail_closed(
            fail_closed.is_some(),
            match surface {
                OperationSurface::Path => request_schema_severity(change),
                OperationSurface::Webhook => response_schema_severity(change),
            },
        ),
        ChangeKind::ResponseAdded { .. } => Severity::NonBreaking,
        ChangeKind::ResponseRemoved { .. } => Severity::Breaking,
        // A server that stops accepting a media type breaks the clients
        // that send it; one that stops offering a media type breaks the
        // clients that negotiate it with `Accept` (#154).
        ChangeKind::RequestMediaTypeAdded { .. } | ChangeKind::ResponseMediaTypeAdded { .. } => {
            Severity::NonBreaking
        }
        ChangeKind::RequestMediaTypeRemoved { .. }
        | ChangeKind::ResponseMediaTypeRemoved { .. } => Severity::Breaking,
        ChangeKind::OperationIdChanged {
            old: None,
            new: Some(_),
        } => Severity::NonBreaking,
        ChangeKind::OperationIdChanged { .. } => Severity::Breaking,
        ChangeKind::DeprecatedChanged { .. } => Severity::NonBreaking,
        ChangeKind::SecurityChanged { change, inherited } => match surface {
            OperationSurface::Path => security_severity(change.old_callers),
            OperationSurface::Webhook => match security_severity(change.new_callers) {
                Severity::Breaking if *inherited => Severity::Review,
                severity => severity,
            },
        },
        ChangeKind::ResponseSchemaChanged {
            change,
            fail_closed,
            ..
        } => self::fail_closed(
            fail_closed.is_some(),
            match surface {
                OperationSurface::Path => response_schema_severity(change),
                OperationSurface::Webhook => request_schema_severity(change),
            },
        ),
        ChangeKind::ComponentSchemaChanged {
            direction,
            change,
            negated,
            fail_closed,
            ..
        } => self::fail_closed(
            fail_closed.is_some(),
            match (negated, direction) {
                (true, _) => Severity::Review,
                (false, Direction::Request) => request_schema_severity(change),
                (false, Direction::Response) => response_schema_severity(change),
            },
        ),
    }
}

/// The security rows for the callers that existed before (#280).
fn security_severity(callers: Acceptance) -> Severity {
    match callers {
        Acceptance::Refused => Severity::Breaking,
        Acceptance::Unclear => Severity::Review,
        Acceptance::Accepted => Severity::NonBreaking,
    }
}

/// A change that fails closed ([`FailClosed`]) is never Review: Review
/// becomes Breaking; classified verdicts stand (Severity.lean's `failClosed`).
fn fail_closed(closed: bool, severity: Severity) -> Severity {
    if closed && severity == Severity::Review {
        Severity::Breaking
    } else {
        severity
    }
}

/// True when the change moves a boolean keyword whose absent value is
/// `default` to `flag` (#184): adding it counts only when `flag` is not the
/// default (writing the default changes nothing), changing it counts when the
/// new value is `flag`, and removing it counts only when the old value was
/// not `flag` and the default is (dropping the keyword leaves its default).
fn became(kind: &ValueChangeKind, flag: bool, default: bool) -> bool {
    match kind {
        ValueChangeKind::Added(Value::Bool(now)) => *now == flag && flag != default,
        ValueChangeKind::Changed {
            new: Value::Bool(now),
            ..
        } => *now == flag,
        ValueChangeKind::Removed(Value::Bool(was)) => *was != flag && default == flag,
        _ => false,
    }
}

/// True when a boolean keyword is written or dropped at its default value,
/// which changes nothing (#184).
fn at_default(kind: &ValueChangeKind, default: bool) -> bool {
    matches!(
        kind,
        ValueChangeKind::Added(Value::Bool(value)) | ValueChangeKind::Removed(Value::Bool(value))
            if *value == default
    )
}

/// The `(request, response)` rows of the changes that move a set of accepted
/// values as a whole: a changed `type` (#282), a member of a composition that has
/// no partner (#283), and a bound (#284). `None` for any other change.
fn set_rows(change: &ValueChange) -> Option<(Severity, Severity)> {
    use Severity::{Breaking, NonBreaking, Review};
    use ValueChangeKind::{Added, Changed, Removed};

    let evidence = &change.evidence;
    let review_if = |unsure: bool, row: Severity| if unsure { Review } else { row };
    let (request, response) = match (locate(&change.pointer), &change.kind) {
        (Location::Type, Changed { old, new }) => {
            let (Some(old), Some(new)) = (types_of_keyword(old), types_of_keyword(new)) else {
                return Some((Breaking, Breaking));
            };
            let fits = |fits: bool| if fits { NonBreaking } else { Breaking };
            (fits(old & !new == 0), fits(new & !old == 0))
        }
        // The whole keyword: an absent `type` accepts anything, but what took
        // its place, or the client's reading of it, cannot be told from here.
        (Location::Type, _) => (Breaking, Breaking),
        (Location::Alternative, Added(member)) => (
            NonBreaking,
            if (writes_null(member) || evidence.accepts_null) && !evidence.null_on_both_sides {
                Breaking
            } else {
                Review
            },
        ),
        (Location::Alternative, Removed(member)) => (
            if is_null_type(member) && evidence.null_on_both_sides {
                Review
            } else {
                Breaking
            },
            NonBreaking,
        ),
        (Location::Conjunct, Added(member) | Removed(member))
            if assertion(member) == Assertion::Any || evidence.asserts_nothing =>
        {
            return Some((NonBreaking, NonBreaking));
        }
        (Location::Conjunct, Added(_)) => (
            review_if(evidence.declares_properties, Breaking),
            review_if(evidence.feeds_unevaluated, NonBreaking),
        ),
        (Location::Conjunct, Removed(_)) => (
            review_if(
                evidence.declares_properties || evidence.feeds_unevaluated,
                NonBreaking,
            ),
            Breaking,
        ),
        (Location::Bound, kind) => match bound_move(evidence, &change.pointer, kind) {
            Move::Tightened => (Breaking, NonBreaking),
            Move::Loosened => (NonBreaking, Review),
            Move::Both => (Breaking, Review),
            Move::Same | Move::Unknown => (Review, Review),
        },
        _ => return None,
    };
    Some((request, response))
}

/// What became of the values that the bound at `pointer` accepts: what its schema as a
/// whole says ([`super::Evidence`]), else what the two values say.
fn bound_move(evidence: &super::Evidence, pointer: &str, kind: &ValueChangeKind) -> Move {
    if evidence.refuses_nothing {
        Move::Unknown
    } else if evidence.tightens_bound {
        Move::Tightened
    } else if evidence.loosens_bound {
        Move::Loosened
    } else {
        // No bound has a character that a pointer escapes.
        own_move(pointer.rsplit('/').next().unwrap_or_default(), kind)
    }
}

/// The `(request, response)` rows of a change to a schema.
///
/// A row that is Non-breaking in one direction only says that a set of accepted
/// values grew (requests) or shrank (responses). In a member of a `oneOf` that
/// may overlap another one that is not so for the `oneOf`, which refuses a value
/// that two members match, so the row is Review there. A row that is
/// Non-breaking in both directions does not rest on a set of values. The same holds for
/// a bound where what is in force beside a `$ref` is not certain
/// ([`super::Evidence::siblings_unclear`]).
fn schema_severities(change: &ValueChange) -> (Severity, Severity) {
    let rows = (request_row(change), response_row(change));
    let is_open = change.evidence.may_overlap || change.evidence.siblings_unclear;
    match rows {
        (Severity::NonBreaking, Severity::NonBreaking) => rows,
        (Severity::NonBreaking, response) if is_open => (Severity::Review, response),
        (request, Severity::NonBreaking) if is_open => (request, Severity::Review),
        _ => rows,
    }
}

/// Whether the severity of `change` depends on whether it is in a member of a
/// `oneOf` that may overlap another ([`super::Evidence::may_overlap`]).
pub(crate) fn overlap_matters(change: &ValueChange) -> bool {
    let safe = |severity| severity == Severity::NonBreaking;
    safe(request_row(change)) != safe(response_row(change))
}

/// Whether `change` is one of a bound whose severity depends on whether it is certain what
/// is in force around it ([`super::Evidence::siblings_unclear`]).
pub(crate) fn siblings_matter(change: &ValueChange) -> bool {
    locate(&change.pointer) == Location::Bound && overlap_matters(change)
}

fn request_schema_severity(change: &ValueChange) -> Severity {
    schema_severities(change).0
}

fn response_schema_severity(change: &ValueChange) -> Severity {
    schema_severities(change).1
}

fn request_row(change: &ValueChange) -> Severity {
    use ValueChangeKind::{Added, Removed};

    if under_not(&change.pointer) {
        return Severity::Review;
    }

    // The class rows (#167), after `under_not` and before the keyword rows:
    // one call on the record itself, so the reader applies the same position
    // guard and the same record-shape rule as the comparison that produced it.
    if let Some((request, _)) = class_verdicts(&change.pointer, &change.kind) {
        return request;
    }

    if let Some((request, _)) = set_rows(change) {
        return request;
    }

    match (locate(&change.pointer), &change.kind) {
        (Location::RequiredElement, Added(_)) => Severity::Breaking,
        (Location::RequiredElement, Removed(_)) => Severity::NonBreaking,
        // `const` added narrows (the schema now admits one value); removed
        // widens; changed is a removal plus an addition, so neither pure
        // direction, and an old client sending the old value now fails.
        (Location::Const, Added(_)) => Severity::Breaking,
        (Location::Const, Removed(_)) => Severity::NonBreaking,
        (Location::Const, ValueChangeKind::Changed { .. }) => Severity::Breaking,
        (Location::Property, Removed(_)) => Severity::Breaking,
        (Location::Property, Added(_)) => Severity::NonBreaking,
        (Location::EnumElement, Removed(_)) => Severity::Breaking,
        (Location::EnumElement, Added(_)) => Severity::NonBreaking,
        (Location::Enum, Added(_)) => Severity::Breaking,
        (Location::Enum, Removed(_)) => Severity::NonBreaking,
        // `additionalProperties` defaults to `true`, `nullable` to `false`.
        // The `additionalProperties` rows themselves are the class rows above
        // (#167): its absent value *is* *any*, so a one-sided record there is a
        // class pair. These two keyword arms stay for a non-schema-position
        // pointer whose `locate` is still `additionalProperties`
        // (`/allOf/not/additionalProperties`), matching Severity.lean's
        // `requestRule` (Q-4).
        (Location::AdditionalProperties, kind) if at_default(kind, true) => Severity::NonBreaking,
        (Location::AdditionalProperties, kind) if became(kind, false, true) => Severity::Breaking,
        (Location::Nullable, kind) if at_default(kind, false) => Severity::NonBreaking,
        (Location::Nullable, kind) if became(kind, true, false) => Severity::NonBreaking,
        (Location::Nullable, kind) if became(kind, false, false) => Severity::Breaking,
        _ => Severity::Review,
    }
}

fn response_row(change: &ValueChange) -> Severity {
    use ValueChangeKind::{Added, Changed, Removed};

    if change.pointer.is_empty()
        && let Changed {
            new: Value::Null, ..
        } = &change.kind
    {
        // The response used to document a body and no longer does.
        return Severity::Breaking;
    }

    if under_not(&change.pointer) {
        return Severity::Review;
    }

    if let Some((_, response)) = class_verdicts(&change.pointer, &change.kind) {
        return response;
    }

    if let Some((_, response)) = set_rows(change) {
        return response;
    }

    match (locate(&change.pointer), &change.kind) {
        (Location::Property, Removed(_)) => Severity::Breaking,
        (Location::Property, Added(_)) => Severity::NonBreaking,
        // `const` removed or changed is Review: a client that matched the old
        // value no longer sees it, and the new value may be unknown to it.
        (Location::Const, Added(_)) => Severity::NonBreaking,
        (Location::Const, Removed(_)) => Severity::Review,
        (Location::Const, ValueChangeKind::Changed { .. }) => Severity::Review,
        // Narrowing what the server returns cannot break a client (#169). A
        // component shared with a request still reports its request-side
        // removal as breaking.
        (Location::EnumElement, Removed(_)) => Severity::NonBreaking,
        (Location::EnumElement, Added(_)) => Severity::Review,
        // Dropping the whole restriction widens the response like adding a
        // member does; adding one narrows it.
        (Location::Enum, Removed(_)) => Severity::Review,
        (Location::Enum, Added(_)) => Severity::NonBreaking,
        (Location::RequiredElement, Removed(_)) => Severity::Breaking,
        (Location::RequiredElement, Added(_)) => Severity::NonBreaking,
        // Kept for a non-schema-position pointer, matching
        // Severity.lean's `responseRule` (Q-4).
        (Location::AdditionalProperties, kind) if at_default(kind, true) => Severity::NonBreaking,
        (Location::Nullable, kind) if at_default(kind, false) => Severity::NonBreaking,
        (Location::Nullable, kind) if became(kind, true, false) => Severity::Breaking,
        (Location::Nullable, kind) if became(kind, false, false) => Severity::NonBreaking,
        _ => Severity::Review,
    }
}
