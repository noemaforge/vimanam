// ── generic value differ ────────────────────────────────────────────────────

use std::borrow::Cow;
use std::collections::HashMap;

use serde_json::{Map, Value};

use super::align::{Member, Place, UNIONS, aligned_members, members};
use super::bounds::{BESIDE, Bounds, Report, is_bound};
use crate::diff::{Severity, overlap_matters};
use crate::utils::decode_json_pointer_token;

/// One difference between two canonical JSON values.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueChange {
    /// JSON pointer (RFC 6901) from the schema root, e.g. `/properties/pricing`
    /// or `/items/type`. Elements of the order-insensitive `required` and
    /// `enum` sets are addressed as `/required/<name>` and `/enum/<value>`.
    /// The empty pointer is the root itself.
    pub pointer: String,
    /// The concrete difference or operation applied at this location.
    pub kind: ValueChangeKind,
    /// What the severity rules need to know that neither the pointer nor the
    /// values say (#281).
    pub evidence: Evidence,
}

/// What the comparison found out about a change beside the values it carries.
/// The severity of a change is a function of its pointer, its values and this,
/// so everything here is part of the change's record and of its ID.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Evidence {
    /// The change is in, or is, a member of a `oneOf` that may match a value
    /// another member matches too. `oneOf` refuses such a value, so what widens
    /// the member can narrow the schema and the reverse. Set only where that
    /// decides the severity.
    pub may_overlap: bool,
    /// A member that accepts `null` came or went on one side, and the other side
    /// accepts `null` as well.
    pub null_on_both_sides: bool,
    /// The member of an `allOf` that came or went declares properties, or may, for
    /// which the property rows and the set of accepted values disagree: one that was
    /// removed declared some, one that was added declares only optional ones.
    pub declares_properties: bool,
    /// The member of a union that came accepts `null`, or may, though it does not
    /// write so itself: through a reference, a value, a union of its own, or because
    /// it says nothing about types.
    pub accepts_null: bool,
    /// The member of an `allOf` that came or went evaluates properties or items, or
    /// may, and a document writes the `unevaluatedProperties` or `unevaluatedItems`
    /// that reads that: such a keyword accepts more with the member than without.
    pub feeds_unevaluated: bool,
    /// The member of an `allOf` that came or went refers to a schema that accepts
    /// everything.
    pub asserts_nothing: bool,
    /// The bound refuses nothing that the old version accepted: no type that both
    /// versions accept is one it is about, or every value that the old version lists
    /// passes it (#284). Set only on a change that would read as a stricter bound.
    pub refuses_nothing: bool,
    /// The values alone do not say what became of the limit, or say something else
    /// than the other keywords of the schema: together they refuse more, and accept
    /// nothing that was refused.
    pub tightens_bound: bool,
    /// The same the other way round: together they accept more, and refuse nothing
    /// that was accepted.
    pub loosens_bound: bool,
    /// It is not certain what is in force beside a `$ref` around the bound: a `type`,
    /// `format`, `enum`, `const` or `nullable` there replaces something else that the
    /// target says, the target may have to be read without a bound beside it, or an
    /// `exclusiveMinimum: true` there may be about the target's `minimum`. So what
    /// refuses less, or lets less through, may not be all that changed. Set only on a
    /// bound, where that decides the severity.
    pub siblings_unclear: bool,
}

impl Evidence {
    /// Each finding under its name in JSON output, with what it tells a reader.
    pub(crate) fn findings(self) -> [(&'static str, &'static str, bool); 10] {
        [
            (
                "may_overlap",
                "a value may match more than one member of the `oneOf`",
                self.may_overlap,
            ),
            (
                "null_on_both_sides",
                "both versions accept `null` somewhere in this schema",
                self.null_on_both_sides,
            ),
            (
                "declares_properties",
                "the member declares properties, or may",
                self.declares_properties,
            ),
            (
                "accepts_null",
                "the member accepts `null`, or may",
                self.accepts_null,
            ),
            (
                "feeds_unevaluated",
                "an `unevaluatedProperties` or `unevaluatedItems` may depend on the member",
                self.feeds_unevaluated,
            ),
            (
                "asserts_nothing",
                "the member refers to a schema that accepts everything",
                self.asserts_nothing,
            ),
            (
                "refuses_nothing",
                "the limit refuses nothing that was accepted before",
                self.refuses_nothing,
            ),
            (
                "tightens_bound",
                "the limit became stricter",
                self.tightens_bound,
            ),
            (
                "loosens_bound",
                "the limit became looser",
                self.loosens_bound,
            ),
            (
                "siblings_unclear",
                "what is in force beside a `$ref` is not certain",
                self.siblings_unclear,
            ),
        ]
    }
}

impl ValueChange {
    /// A change that its pointer and values describe in full.
    pub fn new(pointer: impl Into<String>, kind: ValueChangeKind) -> Self {
        ValueChange {
            pointer: pointer.into(),
            kind,
            evidence: Evidence::default(),
        }
    }
}

/// An addition, removal, or replacement of a canonical JSON value.
#[derive(Debug, Clone, PartialEq)]
pub enum ValueChangeKind {
    /// A value exists only in the new schema.
    Added(Value),
    /// A value exists only in the old schema.
    Removed(Value),
    /// A value differs between the old and new schemas.
    Changed {
        /// The old canonical JSON value.
        old: Value,
        /// The new canonical JSON value.
        new: Value,
    },
}

// ── schema grammar ──────────────────────────────────────────────────────────

/// What a JSON pointer into a schema addresses, as far as the severity rules
/// care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Location {
    /// A `type` keyword.
    Type,
    /// A member of a `required` array.
    RequiredElement,
    /// A member of an `enum` array.
    EnumElement,
    /// A whole `enum` keyword, present on one side only (#175 review): the
    /// schema gained or lost its value restriction.
    Enum,
    /// A named property (the schema under `properties/<name>`).
    Property,
    /// An `additionalProperties` keyword.
    AdditionalProperties,
    /// A keyword that bounds an instance ([`super::bounds::KEYWORDS`]).
    Bound,
    /// A `nullable` keyword.
    Nullable,
    /// A `const` keyword (#167): the one instance value the schema admits.
    Const,
    /// A member of an `anyOf` or `oneOf` (#283): one of the schemas a value may
    /// match.
    Alternative,
    /// A member of an `allOf` (#283): one of the schemas a value has to match.
    Conjunct,
    /// Anything else (`format`, `default`, a `prefixItems` element, ...).
    Other,
}

/// The grammatical role of one node in a schema tree. Both the differ
/// ([`diff_values`]) and the pointer classifier ([`locate`]) walk the tree with
/// this state, so keyword semantics (set comparison of `required`, per-member
/// reporting of `properties`, "`type` is a type") apply only where the JSON
/// Schema grammar puts a keyword — never to a *property* that happens to be
/// called `properties`, `required`, `enum` or `type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    /// A schema object: its keys are keywords.
    Schema,
    /// A `properties`/`patternProperties` map: its keys are field names, its
    /// values schemas.
    PropertyMap,
    /// An `allOf`/`oneOf`/`anyOf`/`prefixItems` list: its elements are schemas,
    /// and each one is a [`Location`] of this kind.
    SchemaList(Location),
    /// A `required`/`enum` array: compared as a set of opaque members.
    Set(Location),
    /// Anything else (`default`, `example`, a set member, an unknown keyword's
    /// value): compared generically, with no keyword semantics.
    Opaque,
}

impl Node {
    /// The role of the child reached from `self` through `segment` (an object
    /// key or array index).
    fn child(self, segment: &str) -> Node {
        match self {
            Node::Schema => match segment {
                "properties" | "patternProperties" => Node::PropertyMap,
                // `prefixItems` is a list of schemas like the composition
                // keywords (#167): its element positions are schema positions,
                // so a change inside one takes the keyword rows, exactly as
                // inside `items`.
                "allOf" => Node::SchemaList(Location::Conjunct),
                "oneOf" | "anyOf" => Node::SchemaList(Location::Alternative),
                "prefixItems" => Node::SchemaList(Location::Other),
                "items" | "additionalProperties" | "not" => Node::Schema,
                "required" => Node::Set(Location::RequiredElement),
                "enum" => Node::Set(Location::EnumElement),
                _ => Node::Opaque,
            },
            Node::PropertyMap | Node::SchemaList(_) => Node::Schema,
            Node::Set(_) | Node::Opaque => Node::Opaque,
        }
    }

    /// What the child reached from `self` through `segment` *is*, for the
    /// severity rules.
    fn locate(self, segment: &str) -> Location {
        match self {
            Node::Schema => match segment {
                "type" => Location::Type,
                "nullable" => Location::Nullable,
                "enum" => Location::Enum,
                "additionalProperties" => Location::AdditionalProperties,
                "const" => Location::Const,
                _ if is_bound(segment) => Location::Bound,
                _ => Location::Other,
            },
            Node::PropertyMap => Location::Property,
            Node::Set(element) => element,
            // Only an index names a member.
            Node::SchemaList(member) if is_index(segment) => member,
            Node::SchemaList(_) | Node::Opaque => Location::Other,
        }
    }
}

/// Classifies `pointer` by walking it with the schema grammar in mind: under
/// `properties` the next segment is a field name (so a field called `type` is a
/// property, not a type keyword), under `allOf` it is an index, and so on.
pub(crate) fn locate(pointer: &str) -> Location {
    let mut node = Node::Schema;
    let mut location = Location::Other;
    for segment in pointer.split('/').skip(1) {
        let segment = decode_json_pointer_token(segment);
        location = node.locate(&segment);
        node = node.child(&segment);
    }
    location
}

/// An array index in a JSON Pointer: a non-empty run of ASCII digits. Only an
/// index names an element of `allOf`/`oneOf`/`anyOf`/`prefixItems`, so
/// `/allOf/0` is a schema position and `/allOf/not` is not (Severity.lean's
/// `isIndex`).
fn is_index(segment: &str) -> bool {
    !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit())
}

/// Whether a pointer leaves the schema grammar: a change there is one that only
/// inlining references can multiply.
pub(crate) fn leaves_grammar(pointer: &str) -> bool {
    let mut node = Node::Schema;
    pointer.split('/').skip(1).any(|segment| {
        node = node.child(&decode_json_pointer_token(segment));
        node == Node::Opaque
    })
}

/// Whether a pointer denotes a schema value, not an opaque literal or name map.
///
/// A pointer is a schema position when the node it reaches is a schema **and**
/// every segment under a composition list is an array index: `allOf/not` and
/// `allOf/items` are not schema positions, `allOf/0` and `anyOf/0/not` are
/// (Severity.lean's `schemaPosition`). The grammar stops where the comparison
/// walk stops, so `$defs`, `dependentSchemas`, `contains`, `propertyNames`,
/// `if`/`then`/`else` and `contentSchema` are not schema positions.
///
/// Unconditional, because the severity table reads it in every build (#167).
pub(crate) fn schema_position(pointer: &str) -> bool {
    if pointer.is_empty() {
        return true;
    }
    if !pointer.starts_with('/') {
        return false;
    }
    let mut node = Node::Schema;
    for segment in pointer.split('/').skip(1) {
        let segment = decode_json_pointer_token(segment);
        if matches!(node, Node::SchemaList(_)) && !is_index(&segment) {
            return false;
        }
        node = node.child(&segment);
    }
    node == Node::Schema
}

/// The OpenAPI-facing name of [`schema_position`] (kept for its callers).
#[cfg(feature = "openapi")]
pub(crate) fn is_schema_position(pointer: &str) -> bool {
    schema_position(pointer)
}

/// The assertion class of a schema-position value (JSON Schema 2020-12 §4.3.2).
/// `Any` accepts every instance, `Never` accepts none, and everything else is a
/// constraint. It decides one thing: whether a change is a change of assertion
/// class at all, which is the one thing no keyword names (#167).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Assertion {
    /// `true`, or an object none of whose keys asserts.
    Any,
    /// `false`, or an object whose only asserting key is `not` with an `Any`
    /// value.
    Never,
    /// Everything else. An unrecognised key counts as asserting, so the
    /// classification reports more, never less.
    Constraint,
}

/// Keys whose presence does not constrain an instance: the keys
/// canonicalisation drops ([`crate::utils::ANNOTATION_KEYS`]), plus the ones
/// Vimanam reports but that make no instance invalid.
///
/// Written as the annotation list plus the rest, so a key cannot be added to
/// canonicalisation and missed by the classifier. The two lists are not the
/// same list and must not be merged: `format` is assertion-free but **is**
/// compared (a `/format` edit is Review), and `default`/`examples` are
/// assertion-free and semantic. Assertion class answers "can this make an
/// instance invalid"; canonicalisation answers "is this prose".
///
/// `contentEncoding`/`contentMediaType`/`contentSchema` are deliberately
/// absent: their comparison is Review anyway, and calling them *any* would make
/// `additionalProperties: {}` → `{"contentEncoding": "base64"}` a move between
/// two *any* values — Non-breaking at that keyword instead of Review.
pub(crate) fn is_assertion_free(key: &str) -> bool {
    key.starts_with("x-")
        || crate::utils::ANNOTATION_KEYS.contains(&key)
        || matches!(
            key,
            "default" | "examples" | "readOnly" | "writeOnly" | "format" | "$comment"
        )
}

/// Whether a value accepts everything, read one level deep: `true`, or an
/// object none of whose keys asserts.
fn assertion_any(value: &Value) -> bool {
    match value {
        Value::Bool(true) => true,
        Value::Object(map) => map.keys().all(|key| is_assertion_free(key)),
        _ => false,
    }
}

/// Whether a value is in the `never` assertion class: `false`, or an object
/// whose only asserting key is `not` with an `any` value. Used by the
/// comparison walk, which only needs to know whether a side accepts nothing;
/// unlike [`assertion`] it does not classify ordinary objects.
fn is_never(value: &Value) -> bool {
    match value {
        Value::Bool(false) => true,
        Value::Object(map) => is_never_object(map),
        _ => false,
    }
}

/// [`is_never`] for an object. The comparison does not look inside a schema
/// pair with such a side, so the reference walk reports nothing there either.
pub(crate) fn is_never_object(map: &Map<String, Value>) -> bool {
    let mut has_not = false;
    for key in map.keys() {
        if is_assertion_free(key) {
            continue;
        }
        if key != "not" {
            return false;
        }
        has_not = true;
    }
    has_not && map.get("not").is_some_and(assertion_any)
}

/// The assertion class of a schema-position value (JSON Schema 2020-12 §4.3.2):
/// *any* is `true` or an object none of whose keys asserts; *never* is `false`
/// or an object whose only asserting key is `not` with an *any* value —
/// `{"not": {}}`, `{"not": true}`, `{"not": {"default": 5}}`; anything else is a
/// constraint. It is one level deep: `{"not": {"not": {}}}` and `{"not":
/// false}` accept everything too, but recognising that would mean evaluating the
/// schema rather than reading one key, so they are constraints.
pub(crate) fn assertion(value: &Value) -> Assertion {
    match value {
        Value::Bool(true) => Assertion::Any,
        Value::Bool(false) => Assertion::Never,
        Value::Object(map) => {
            let mut only_not = false;
            for key in map.keys() {
                if is_assertion_free(key) {
                    continue;
                }
                if key != "not" || only_not {
                    return Assertion::Constraint;
                }
                only_not = true;
            }
            if !only_not {
                return Assertion::Any;
            }
            match map.get("not") {
                Some(inner) if assertion_any(inner) => Assertion::Never,
                _ => Assertion::Constraint,
            }
        }
        _ => Assertion::Constraint,
    }
}

/// The canonical comparison form of a value at `node` (JSON Schema 2020-12
/// §4.3.2): at a schema position `true` is `{}` and `false` is `{"not": {}}`.
/// The recursion follows [`Node::child`], so it descends exactly where the walk
/// descends and a boolean at a *value* position (`default`, `const`, an `enum`
/// member, a `required` name, an unknown key) is returned unchanged. Each
/// rewrite removes one boolean literal and introduces none (`{"not": {}}` holds
/// no boolean), so it terminates and `{"not": {"not": {}}}` is a fixed point.
///
/// Comparison only: the model, `spec_json` and every reported payload keep what
/// the document wrote.
fn canonical_assertion(node: Node, value: &Value) -> Cow<'_, Value> {
    match (node, value) {
        (Node::Schema, Value::Bool(true)) => Cow::Owned(Value::Object(Map::new())),
        (Node::Schema, Value::Bool(false)) => {
            let mut map = Map::new();
            map.insert("not".to_string(), Value::Object(Map::new()));
            Cow::Owned(Value::Object(map))
        }
        (Node::Schema, Value::Object(map)) => {
            canonical_object(value, map, |key| Node::Schema.child(key))
        }
        (Node::PropertyMap, Value::Object(map)) => canonical_object(value, map, |_| Node::Schema),
        (Node::SchemaList(_), Value::Array(items)) => canonical_array(value, items),
        _ => Cow::Borrowed(value),
    }
}

/// `value` in its one-level assertion-equivalent object form: `true` is `{}` and
/// `false` is `{"not": {}}`; everything else is returned as it is. This is the
/// substitution that lets a `Bool`↔`Object` pair reach the key walk (`true` →
/// `{"type": "string"}` must still reach the `type` row); it is *not* the
/// canonical form, and it is applied at the node being compared only.
fn object_form(value: &Value) -> Cow<'_, Value> {
    match value {
        Value::Bool(true) => Cow::Owned(Value::Object(Map::new())),
        Value::Bool(false) => {
            let mut map = Map::new();
            map.insert("not".to_string(), Value::Object(Map::new()));
            Cow::Owned(Value::Object(map))
        }
        _ => Cow::Borrowed(value),
    }
}

/// An object whose values are canonicalised at `child(key)`, borrowing when
/// nothing changed.
fn canonical_object<'v, F>(value: &'v Value, map: &Map<String, Value>, child: F) -> Cow<'v, Value>
where
    F: Fn(&str) -> Node,
{
    let mut changed = false;
    let mut out = Map::with_capacity(map.len());
    for (key, entry) in map {
        let canonical = canonical_assertion(child(key), entry);
        changed |= matches!(canonical, Cow::Owned(_));
        out.insert(key.clone(), canonical.into_owned());
    }
    if changed {
        Cow::Owned(Value::Object(out))
    } else {
        Cow::Borrowed(value)
    }
}

/// An array whose elements are canonicalised at `Node::Schema`, borrowing when
/// nothing changed.
fn canonical_array<'v>(value: &'v Value, items: &[Value]) -> Cow<'v, Value> {
    let mut changed = false;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let canonical = canonical_assertion(Node::Schema, item);
        changed |= matches!(canonical, Cow::Owned(_));
        out.push(canonical.into_owned());
    }
    if changed {
        Cow::Owned(Value::Array(out))
    } else {
        Cow::Borrowed(value)
    }
}

/// The class pair a record stands for, or `None` when the keyword rows decide.
///
/// A `Changed` record is a class pair only when one side accepts nothing: a pair
/// with both sides present and neither `Never` has a keyword to compare at every
/// position, `additionalProperties` included, so the comparison reports those
/// keys instead. A written-or-dropped keyword is a move from/to *any* at
/// `additionalProperties` alone, because that is the only keyword whose absent
/// value is *any*. Everywhere a one-sided record is the keyword's own row
/// (`items` gaining `true` is the `items` row; a property whose schema was
/// `true` and is gone is `property`/`removed`).
fn class_pair(at: Location, kind: &ValueChangeKind) -> Option<(Assertion, Assertion)> {
    match kind {
        ValueChangeKind::Changed { old, new } => {
            let (from, to) = (assertion(old), assertion(new));
            if from == Assertion::Never || to == Assertion::Never {
                Some((from, to))
            } else {
                None
            }
        }
        ValueChangeKind::Added(value) if at == Location::AdditionalProperties => {
            Some((Assertion::Any, assertion(value)))
        }
        ValueChangeKind::Removed(value) if at == Location::AdditionalProperties => {
            Some((assertion(value), Assertion::Any))
        }
        _ => None,
    }
}

/// The class rows for one record, or `None` when the keyword rows decide. The
/// single source of the class table: the comparison walk calls it to decide
/// whether to report one record at the pointer, and the two severity tables call
/// it on the record they were handed, so the two cannot disagree about the
/// verdict, the position or the record shape.
///
/// Returns `None` unless the pointer is a schema position, so a class verdict
/// cannot be applied where the walk would not have applied it: `/default`,
/// `/const` and `/enum/<member>` are data to both readers.
pub(crate) fn class_verdicts(
    pointer: &str,
    kind: &ValueChangeKind,
) -> Option<(Severity, Severity)> {
    if !schema_position(pointer) {
        return None;
    }
    let at = locate(pointer);
    let (from, to) = class_pair(at, kind)?;
    class_verdicts_for_pair(at, from, to)
}

fn class_verdicts_for_pair(
    at: Location,
    from: Assertion,
    to: Assertion,
) -> Option<(Severity, Severity)> {
    Some(match (at, from, to) {
        (_, _, Assertion::Never) if from != Assertion::Never => {
            (Severity::Breaking, Severity::Review)
        }
        (_, Assertion::Never, _) if to != Assertion::Never => (
            if at == Location::AdditionalProperties {
                Severity::Review
            } else {
                Severity::NonBreaking
            },
            Severity::Review,
        ),
        (Location::AdditionalProperties, Assertion::Any, Assertion::Any) => {
            (Severity::NonBreaking, Severity::NonBreaking)
        }
        (Location::AdditionalProperties, _, _) if from != to => {
            (Severity::Review, Severity::Review)
        }
        _ => return None,
    })
}

/// Whether two JSON values are the same value (JSON Schema 2020-12 §4.2.2):
/// numbers compare mathematically, so `1` and `1.0` are one number, and arrays
/// and objects compare structurally with that same rule at every depth.
///
/// JSON numbers are compared with all the digits that were written. A YAML number
/// with a fraction was rounded to an `f64` when it was read.
pub(crate) fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => numbers_equal(x, y),
        (Value::Array(xs), Value::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| values_equal(x, y))
        }
        (Value::Object(xs), Value::Object(ys)) => {
            if xs.len() != ys.len() {
                return false;
            }
            // Common case: both maps have the same keys in the same order.
            let mut same_keys = true;
            for ((xk, xv), (yk, yv)) in xs.iter().zip(ys.iter()) {
                if xk != yk {
                    same_keys = false;
                    break;
                }
                if !values_equal(xv, yv) {
                    return false;
                }
            }
            if same_keys {
                return true;
            }
            xs.iter()
                .all(|(key, x)| ys.get(key).is_some_and(|y| values_equal(x, y)))
        }
        _ => a == b,
    }
}

/// Mathematical equality of two JSON numbers.
fn numbers_equal(a: &serde_json::Number, b: &serde_json::Number) -> bool {
    if let (Some(x), Some(y)) = (a.as_i64(), b.as_i64()) {
        return x == y;
    }
    if let (Some(x), Some(y)) = (a.as_u64(), b.as_u64()) {
        return x == y;
    }
    // The same number is the same `f64`, so the digits are looked at only when two
    // numbers are as close as that.
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if x != y => false,
        _ => a == b || digits_of(a).is_some_and(|digits| digits_of(b) == Some(digits)),
    }
}

/// The sign, the digits without zeros around them, and the power of ten they are
/// multiplied by: the same for `1`, `1.0` and `10e-1`.
fn digits_of(number: &serde_json::Number) -> Option<(bool, String, i64)> {
    let text = number.to_string();
    let (mantissa, power) = match text.split_once(['e', 'E']) {
        Some((mantissa, power)) => (mantissa, power.parse::<i64>().ok()?),
        None => (text.as_str(), 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = format!("{}{fraction}", whole.trim_start_matches('-'));
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some((false, String::new(), 0));
    }
    let short = digits.trim_end_matches('0');
    let zeros = i64::try_from(digits.len() - short.len()).ok()?;
    let power = power
        .checked_sub(i64::try_from(fraction.len()).ok()?)?
        .checked_add(zeros)?;
    Some((whole.starts_with('-'), short.to_string(), power))
}

/// The value to compare `present` against when the key for `child` exists on
/// only one side of a schema object: an empty set for `required` and an empty
/// map for `properties`, so that members are reported one by one
/// (`/required/x`, `/properties/x`) instead of as a single opaque change at
/// `/required` or `/properties`. `None` for every other node, which is then
/// reported whole. That includes `enum`: a missing `enum` permits *every*
/// value, not none, so gaining or losing the keyword is one `/enum` change
/// whose direction is the opposite of a member being added or removed.
fn empty_counterpart(child: Node, present: &Value) -> Option<Value> {
    match child {
        Node::Set(Location::RequiredElement) if present.is_array() => {
            Some(Value::Array(Vec::new()))
        }
        Node::PropertyMap if present.is_object() => Some(Value::Object(serde_json::Map::new())),
        _ => None,
    }
}

/// True when `pointer` addresses a `not` keyword or anything beneath one,
/// walked with the schema grammar so a *property* named `not` does not count.
/// Under `not` every compatibility direction is reversed (narrowing the
/// excluded set widens the schema), so callers leave such changes to review.
pub(crate) fn under_not(pointer: &str) -> bool {
    let mut node = Node::Schema;
    for segment in pointer.split('/').skip(1) {
        let segment = decode_json_pointer_token(segment);
        if node == Node::Schema && segment == "not" {
            return true;
        }
        node = node.child(&segment);
    }
    false
}

/// Encodes a JSON Pointer reference token (RFC 6901): `~` → `~0`, `/` → `~1`.
pub(crate) fn encode_json_pointer_token(token: &str) -> String {
    token.replace('~', "~0").replace('/', "~1")
}

/// The JSON pointer of the decoded `tokens`, from the root.
pub(crate) fn pointer_of(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| format!("/{}", encode_json_pointer_token(token)))
        .collect()
}

/// Reports the differences between `old` and `new`, the two sides' inlined
/// forms of the `required`/`enum` member `member` of the set at `set_pointer`,
/// inside that member (`set_pointer/<member>/...`), compared as plain JSON
/// (#186): a referenced component changed, not the set, and `locate` rates
/// every such pointer `Other`.
pub(crate) fn diff_set_member(
    set_pointer: &str,
    member: &Value,
    old: &Value,
    new: &Value,
    out: &mut Vec<ValueChange>,
) {
    let mut path = set_pointer.to_string();
    push_segment(&mut path, &set_element_segment(member));
    diff_nodes(old, new, Node::Opaque, None, &mut path, out);
}

/// One `required`/`enum` member rewritten without changing what it resolves
/// to (#186): `old` (the old side's member, which names it) became `new`, as
/// a change at `set_pointer/<old>`, which neither table has a row for.
pub(crate) fn set_member_rewritten(set_pointer: &str, old: &Value, new: &Value) -> ValueChange {
    let mut path = set_pointer.to_string();
    push_segment(&mut path, &set_element_segment(old));
    ValueChange::new(
        path,
        ValueChangeKind::Changed {
            old: old.clone(),
            new: new.clone(),
        },
    )
}

/// The pointer segment used for a member of a `required`/`enum` set: the bare
/// string for string members, compact JSON otherwise.
fn set_element_segment(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Appends `/segment` to `path`, returning the length to truncate back to.
fn push_segment(path: &mut String, segment: &str) -> usize {
    let mark = path.len();
    path.push('/');
    if segment.bytes().any(|byte| byte == b'~' || byte == b'/') {
        for ch in segment.chars() {
            match ch {
                '~' => path.push_str("~0"),
                '/' => path.push_str("~1"),
                other => path.push(other),
            }
        }
    } else {
        path.push_str(segment);
    }
    mark
}

/// Reports every difference between `old` and `new` into `out`, addressing each
/// by JSON pointer under `path` (pass an empty `String` for the root). Both
/// values are taken to be schemas.
///
/// Objects are compared key-wise: the old object's keys in order, then any key
/// only the new object has. Where the schema grammar says a keyword sits, the
/// `required` and `enum` arrays are compared as sets, reporting each member
/// added or removed at `/required/<member>` (a missing `required` counts as
/// empty; a missing `enum` is reported whole at `/enum`, see
/// [`empty_counterpart`]);
/// likewise a `properties` map present on one side only reports each property
/// (`/properties/<name>`) rather than the map as a whole. A *property* named
/// `required` or `properties` gets none of that treatment (see [`Node`]).
/// An `allOf`/`anyOf`/`oneOf` list whose members were paired
/// ([`super::align`]) is compared pair by pair, and a member without a partner
/// is `Added` or `Removed`. Every other array is compared index-wise, so a longer
/// list reports `Added` at the extra indices (`/prefixItems/2`) and a shorter one
/// `Removed`. Scalars that differ are `Changed`.
pub(crate) fn diff_values(old: &Value, new: &Value, path: &mut String, out: &mut Vec<ValueChange>) {
    diff_nodes(old, new, Node::Schema, None, path, out);
}

/// [`diff_values`] as a use sees the root of a component through an overlay
/// that voids the [`Respelled`] rules there, all of them. `bounds` is how its bounds
/// are reported then.
fn diff_values_plain(old: &Value, new: &Value, bounds: Bounds, out: &mut Vec<ValueChange>) {
    diff_nodes(
        old,
        new,
        Node::Schema,
        Some(bounds),
        &mut String::new(),
        out,
    );
}

/// One of the [`Respelled`] rules, as a component's root is seen by its
/// uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum RespelledRule {
    /// `enum`/`const` read as one value set.
    ValueSets,
    /// `nullable`, and a `{"type": "null"}` member of a union, skipped when
    /// both sides admit `null`.
    Nullability,
    /// A schema compared with the member of a union it became or was
    /// ([`super::align::align_collapsed`]).
    Collapsed,
    /// The keywords of one end of a range read together, and a bound read beside the
    /// `type`, `format` and values of the schema ([`Bounds`]).
    Bounds,
}

impl RespelledRule {
    /// The rule that decides how the root keyword `key` is reported. For a
    /// union that is about members that write `null` alone.
    pub(crate) fn of_keyword(key: &str) -> Option<Self> {
        match key {
            "enum" | "const" => Some(Self::ValueSets),
            "nullable" | "anyOf" | "oneOf" => Some(Self::Nullability),
            _ => is_bound(key).then_some(Self::Bounds),
        }
    }

    /// Whether sibling keywords beside a `$ref` (an edge's mask) void this
    /// rule at the root of the component it points at. The rule reads the
    /// object the component declares, but the schema in force there is the
    /// overlay merged over it. A sibling `enum` or `const` replaces the one
    /// the component's own was read with, so it voids the value-set rule (any
    /// other sibling is in force on both sides alike and leaves equal sets
    /// equal). A sibling that can reject `null`, or that decides it
    /// (`nullable`, `anyOf`), voids the nullability rule. Any sibling that
    /// constrains anything voids the third: the schema in force is then the
    /// union *and* the sibling on one side, and the plain schema with one of
    /// its keywords replaced on the other. What a bound is read beside voids the last
    /// one. A sibling that is a bound itself hides those of the component of the same
    /// end, or leaves their comparison as it is.
    pub(crate) fn voided_by(self, mask: &[String]) -> bool {
        mask.iter().any(|key| match self {
            Self::ValueSets => matches!(key.as_str(), "enum" | "const"),
            Self::Nullability => {
                matches!(key.as_str(), "nullable" | "anyOf")
                    || NULL_REJECTING.contains(&key.as_str())
            }
            Self::Collapsed => !is_assertion_free(key),
            Self::Bounds => BESIDE.contains(&key.as_str()),
        })
    }
}

/// When [`diff_values`] applies a [`Respelled`] rule at the root of this pair:
/// what it reports there with the rules off, the keywords they read
/// (`enum`, `const`, `nullable`, the bounds) compared one by one, and the members of its
/// unions that came or went and accept `null`. Every other record is the same either
/// way. For the root of a shared component as a use sees it through an overlay
/// ([`RespelledRule::voided_by`]). Not for a pair [`RespelledRule::Collapsed`]
/// applied to, of which every record can differ.
pub(crate) fn plain_root_keywords(old: &Value, new: &Value) -> Option<Vec<ValueChange>> {
    let (old, new) = (object_form(old), object_form(new));
    let (Value::Object(old), Value::Object(new)) = (old.as_ref(), new.as_ref()) else {
        return None;
    };
    let respelled = Respelled::of(old, new);
    // A union keeps only what the rule decides something about: a member of one
    // side that accepts `null`.
    let nulls = |schema: &Map<String, Value>, other: &Map<String, Value>, key: &str| {
        let list = schema.get(key)?;
        let one_sided = |name: &str| other.get(key)?.get(name).is_none().then_some(());
        let kept: Map<String, Value> = super::align::aligned(key, list)?
            .iter()
            .filter(|(name, member)| {
                one_sided(name).is_some()
                    && (writes_null(member)
                        || Member::of(name).is_some_and(|member| member.accepts_null))
            })
            .map(|(name, member)| (name.clone(), member.clone()))
            .collect();
        Some(Value::Object(kept))
    };
    let mut any_null = false;
    let mut keywords = |schema: &Map<String, Value>, other: &Map<String, Value>| {
        let mut kept = Map::new();
        for (key, value) in schema {
            if UNIONS.contains(&key.as_str()) {
                if let Some(nulls) = nulls(schema, other, key) {
                    any_null |= nulls.as_object().is_some_and(|map| !map.is_empty());
                    kept.insert(key.clone(), nulls);
                }
            } else if RespelledRule::of_keyword(key).is_some() {
                kept.insert(key.clone(), value.clone());
            }
        }
        Value::Object(kept)
    };
    let (left, right) = (keywords(old, new), keywords(new, old));
    let bounds = Bounds::plain(old, new);
    if respelled.value_sets.is_none()
        && !any_null
        && !(respelled.nullability && old.get("nullable") != new.get("nullable"))
        && respelled.bounds == bounds
    {
        return None;
    }
    let mut out = Vec::new();
    diff_values_plain(&left, &right, bounds, &mut out);
    Some(out)
}

/// [`diff_values`] starting at an opaque node (matching how `diff_values` walks
/// an OpenAPI `Argument`'s `"schema"` attribute key under `Node::Opaque`).
#[cfg(feature = "openapi")]
pub(crate) fn diff_opaque_values(
    old: &Value,
    new: &Value,
    path: &mut String,
    out: &mut Vec<ValueChange>,
) {
    diff_nodes(old, new, Node::Opaque, None, path, out);
}

/// `plain` turns the [`Respelled`] rules off at this node only, and says how its
/// bounds are reported; children are always compared with them on.
fn diff_nodes(
    old: &Value,
    new: &Value,
    node: Node,
    plain: Option<Bounds>,
    path: &mut String,
    out: &mut Vec<ValueChange>,
) {
    if old == new {
        return;
    }
    // Every record is built from `old`/`new`, so a payload is always the value
    // the document wrote: the canonical and object forms below are inputs to
    // the walk, never payloads.
    let (walk_old, walk_new);
    if node == Node::Schema {
        // Equality on the canonical form: an assertion respelling is no fact,
        // at any depth (#167). Only a boolean side needs the canonical form;
        // object pairs are compared key by key, as Severity.lean's `plain`.
        if (old.is_boolean() || new.is_boolean())
            && values_equal(
                &canonical_assertion(node, old),
                &canonical_assertion(node, new),
            )
        {
            return;
        }
        // Two values that both accept nothing are the same assertion too,
        // even when canonicalisation does not spell them alike
        // (`{"not": {}}` versus `{"not": {"default": 5}}`).
        let old_never = is_never(old);
        let new_never = is_never(new);
        if old_never && new_never {
            return;
        }
        // One class record, as written, rated by the same function the severity
        // tables read. Exactly one side `never` always has a class verdict at a
        // schema position; only build the payload clone when it applies.
        if (old_never || new_never) && schema_position(path) {
            out.push(ValueChange::new(
                path.as_str(),
                ValueChangeKind::Changed {
                    old: old.clone(),
                    new: new.clone(),
                },
            ));
            return;
        }
        // Otherwise a boolean side has to reach the key walk (`true` →
        // `{"type": "string"}` must still take the `type` row), so at this node
        // only it is replaced by its assertion-equivalent object.
        walk_old = object_form(old);
        walk_new = object_form(new);
    } else {
        walk_old = Cow::Borrowed(old);
        walk_new = Cow::Borrowed(new);
    }
    match (walk_old.as_ref(), walk_new.as_ref()) {
        (Value::Object(old_map), Value::Object(new_map)) => {
            let respelled = match plain {
                Some(bounds) => Respelled {
                    bounds,
                    ..Respelled::default()
                },
                None if node == Node::Schema => Respelled::of(old_map, new_map),
                None => Respelled::default(),
            };
            if let Some((old_values, new_values)) = &respelled.value_sets {
                // `const: v` is `enum: [v]`: one side spells its value set with
                // a different keyword, so the sets are compared as an `enum`.
                let mark = push_segment(path, "enum");
                diff_members(old_values, new_values, path, out);
                path.truncate(mark);
            }
            let before = out.len();
            let mut whole = false;
            for (key, old_child) in old_map {
                if respelled.skips(key) {
                    continue;
                }
                let child = node.child(key);
                if let Some(new_child) = new_map.get(key)
                    && let Some(members) = aligned_members(key, old_child, new_child)
                {
                    whole |= members.iter().any(|(member, ..)| member.index().is_none());
                    diff_aligned(key, &members, node, &respelled, path, out);
                    continue;
                }
                let mark = push_segment(path, key);
                match (new_map.get(key), empty_counterpart(child, old_child)) {
                    (Some(new_child), _) => {
                        diff_nodes(old_child, new_child, child, None, path, out)
                    }
                    (None, Some(empty)) => diff_nodes(old_child, &empty, child, None, path, out),
                    (None, None) => out.push(ValueChange::new(
                        path.as_str(),
                        ValueChangeKind::Removed(old_child.clone()),
                    )),
                }
                respelled.bounds.mark(key, path, out);
                path.truncate(mark);
            }
            for (key, new_child) in new_map {
                if old_map.contains_key(key) || respelled.skips(key) {
                    continue;
                }
                let child = node.child(key);
                let mark = push_segment(path, key);
                match empty_counterpart(child, new_child) {
                    Some(empty) => diff_nodes(&empty, new_child, child, None, path, out),
                    None => out.push(ValueChange::new(
                        path.as_str(),
                        ValueChangeKind::Added(new_child.clone()),
                    )),
                }
                respelled.bounds.mark(key, path, out);
                path.truncate(mark);
            }
            if whole {
                drop_repeats(out, before);
            }
        }
        (Value::Array(_), Value::Array(_)) if matches!(node, Node::Set(_)) => {
            diff_sets(old, new, path, out)
        }
        // `anyOf: []`, which is no valid schema (`super::align`).
        (Value::Array(old_items), Value::Array(new_items))
            if node == Node::SchemaList(Location::Alternative)
                && old_items.is_empty() != new_items.is_empty() =>
        {
            out.push(ValueChange::new(
                path.as_str(),
                ValueChangeKind::Changed {
                    old: old.clone(),
                    new: new.clone(),
                },
            ));
        }
        (Value::Array(old_items), Value::Array(new_items)) => {
            let common = old_items.len().min(new_items.len());
            for index in 0..common {
                let segment = index.to_string();
                let child = node.child(&segment);
                let mark = push_segment(path, &segment);
                diff_nodes(&old_items[index], &new_items[index], child, None, path, out);
                path.truncate(mark);
            }
            for (index, item) in old_items.iter().enumerate().skip(common) {
                let mark = push_segment(path, &index.to_string());
                out.push(ValueChange::new(
                    path.as_str(),
                    ValueChangeKind::Removed(item.clone()),
                ));
                path.truncate(mark);
            }
            for (index, item) in new_items.iter().enumerate().skip(common) {
                let mark = push_segment(path, &index.to_string());
                out.push(ValueChange::new(
                    path.as_str(),
                    ValueChangeKind::Added(item.clone()),
                ));
                path.truncate(mark);
            }
        }
        _ if values_equal(old, new) => {}
        _ => out.push(ValueChange::new(
            path.as_str(),
            ValueChangeKind::Changed {
                old: old.clone(),
                new: new.clone(),
            },
        )),
    }
}

/// Keeps one of each change from `start` on. The union a schema is reduced to one
/// member of and that member are both reported at the schema's own pointer, so
/// what both of them wrote, such as `nullable: true`, is removed twice there.
fn drop_repeats(out: &mut Vec<ValueChange>, start: usize) {
    let mut seen: HashMap<String, Vec<usize>> = HashMap::new();
    let found = out.split_off(start);
    for change in found {
        let same = seen.entry(change.pointer.clone()).or_default();
        if !same.iter().any(|&index| out[index] == change) {
            same.push(out.len());
            out.push(change);
        }
    }
}

/// The aligned list `key` of the schema at `path`: each pair is compared, at the
/// index the member has in the new list or, for a schema that is all that is
/// left of a union, at `path` itself; a member of one side is one change.
fn diff_aligned(
    key: &str,
    members: &[(Member, Option<&Value>, Option<&Value>)],
    node: Node,
    respelled: &Respelled,
    path: &mut String,
    out: &mut Vec<ValueChange>,
) {
    for &(member, old, new) in members {
        let mark = path.len();
        if let Some(index) = member.index() {
            push_segment(path, key);
            push_segment(path, &index.to_string());
        }
        let before = out.len();
        let kind = match (old, new) {
            (Some(old), Some(new)) => {
                let child = node.child(key).child("0");
                diff_nodes(old, new, child, None, path, out);
                None
            }
            (Some(old), None) => Some(ValueChangeKind::Removed(old.clone())),
            (None, Some(new)) => Some(ValueChangeKind::Added(new.clone())),
            (None, None) => None,
        };
        // Both sides accept `null` whatever becomes of this member.
        let null = old.or(new).is_some_and(is_null_type) && UNIONS.contains(&key);
        if let Some(kind) = kind
            && !(null && respelled.null_is_settled())
        {
            let mut change = ValueChange::new(path.as_str(), kind);
            let elsewhere = member.null_elsewhere && respelled.reads_members;
            let null_on_both_sides = UNIONS.contains(&key)
                && match member.place {
                    Place::Old(_) => null && (respelled.nullability || elsewhere),
                    _ => {
                        (respelled.old_admits_null || elsewhere)
                            && (member.accepts_null || new.is_some_and(writes_null))
                    }
                };
            change.evidence = Evidence {
                may_overlap: false,
                null_on_both_sides,
                declares_properties: member.declares_properties,
                accepts_null: member.accepts_null,
                feeds_unevaluated: member.feeds_unevaluated,
                asserts_nothing: member.asserts_nothing,
                ..Evidence::default()
            };
            out.push(change);
        }
        if member.may_overlap {
            let mut marked = false;
            for change in &mut out[before..] {
                let matters = overlap_matters(change);
                marked |= matters && !change.evidence.may_overlap;
                change.evidence.may_overlap = matters;
            }
            // What the flag told apart may be one change now.
            if marked {
                drop_repeats(out, before);
            }
        }
        path.truncate(mark);
    }
}

/// Whether a schema says itself that it accepts `null`.
pub(crate) fn writes_null(schema: &Value) -> bool {
    is_null_type(schema) || schema.get("nullable") == Some(&Value::Bool(true))
}

/// Keywords of one schema object pair that are spelled differently but admit
/// the same instances, so the key walk reports nothing for them (#261, #266, #284).
/// Each rule reads several keywords together, which no single keyword row can do.
#[derive(Default)]
struct Respelled<'a> {
    /// `enum` and `const` are compared as the finite set of values they admit
    /// instead of keyword by keyword: the two sides use different keywords
    /// (`enum: [v]` ↔ `const: v`), or a side writes a `const` beside an `enum`
    /// and the two narrow each other, so neither keyword row describes the
    /// change. The sets are the members to
    /// compare; equal sets report nothing.
    value_sets: Option<(Vec<&'a Value>, Vec<&'a Value>)>,
    /// Both sides positively admit `null` ([`admits_null`]): the usual case
    /// is `nullable: true` on one side and a `{"type": "null"}` branch of
    /// `anyOf` on the other, the OpenAPI 3.0 → 3.1 migration of a nullable
    /// wrapper. `NullBranch.lean` proves the dropped record could only have
    /// said that `null` came or went (`skip_sound`). Also set when a side's
    /// witness is a one-sided `oneOf` branch ([`may_admit_null`]): whether
    /// `null` is admitted cannot be told, and the `/oneOf` record that is
    /// always reported then is the Review verdict for it.
    nullability: bool,
    /// Both sides admit `null` for certain, not merely as far as can be told.
    null_certain: bool,
    /// The old side admits `null`, as far as can be told.
    old_admits_null: bool,
    /// Whether what was found of the other side when the members were paired
    /// counts ([`Member::null_elsewhere`]): not where the rules are off.
    reads_members: bool,
    /// Which bounds are reported, and how.
    bounds: Bounds,
}

impl<'a> Respelled<'a> {
    fn of(old: &'a Map<String, Value>, new: &'a Map<String, Value>) -> Self {
        let shape = |schema: &Map<String, Value>| {
            (schema.contains_key("enum"), schema.contains_key("const"))
        };
        // One and the same keyword on both sides: its row already says it.
        // Both keywords on a side narrow each other, so no row alone does.
        let value_sets = if shape(old) == shape(new) && shape(old) != (true, true) {
            None
        } else {
            admitted_values(old).zip(admitted_values(new))
        };
        let (old_certain, new_certain) = (admits_null(old), admits_null(new));
        let old_admits_null = old_certain || may_admit_null(old, new);
        Respelled {
            value_sets,
            nullability: old_admits_null && (new_certain || may_admit_null(new, old)),
            null_certain: old_certain && new_certain,
            old_admits_null,
            reads_members: true,
            bounds: Bounds::of(old, new),
        }
    }

    /// Whether a `{"type": "null"}` member of a union on one side changes
    /// nothing.
    fn null_is_settled(&self) -> bool {
        self.null_certain
    }

    fn skips(&self, key: &str) -> bool {
        match key {
            "enum" | "const" => self.value_sets.is_some(),
            "nullable" => self.nullability,
            _ => is_bound(key) && self.bounds.at(key) == Report::Skipped,
        }
    }
}

/// The finite set of values the `enum` and `const` keywords of one schema
/// object admit: the `enum` members, narrowed to the `const` value when both
/// are written. `None` when neither keyword is present, when `enum` is not an
/// array, or when a value holds a `$ref` (a member that is a reference is
/// compared inside the member, #186).
pub(super) fn admitted_values(schema: &Map<String, Value>) -> Option<Vec<&Value>> {
    admitted_by(schema.get("enum"), schema.get("const"))
}

/// [`admitted_values`] of these two keywords.
pub(super) fn admitted_by<'v>(
    members: Option<&'v Value>,
    constant: Option<&'v Value>,
) -> Option<Vec<&'v Value>> {
    let members = match members {
        Some(Value::Array(members)) => Some(members),
        Some(_) => return None,
        None => None,
    };
    let values: Vec<&Value> = match (members, constant) {
        (None, None) => return None,
        (Some(members), None) => members.iter().collect(),
        (None, Some(constant)) => vec![constant],
        (Some(members), Some(constant)) => members
            .iter()
            .filter(|member| values_equal(member, constant))
            .collect(),
    };
    let written = members.into_iter().flatten().chain(constant);
    if written.into_iter().any(holds_ref) {
        return None;
    }
    Some(values)
}

pub(super) fn holds_ref(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("$ref") || map.values().any(holds_ref),
        Value::Array(items) => items.iter().any(holds_ref),
        _ => false,
    }
}

/// Keywords that can reject `null` whatever else the object says. Every other
/// keyword constrains one instance type (`minLength`, `properties`, ...) or is
/// an annotation, so it lets `null` through.
const NULL_REJECTING: [&str; 10] = [
    "type",
    "enum",
    "const",
    "allOf",
    "oneOf",
    "not",
    "$ref",
    "if",
    "$dynamicRef",
    "$recursiveRef",
];

/// Whether one schema object positively admits `null`
/// (`NullBranch.lean`'s `positive`): it writes `nullable: true`, or it writes
/// an `anyOf` with a branch that is exactly `{"type": "null"}`, or a `oneOf`
/// with one that no other branch overlaps, and no keyword that could still
/// reject `null`. The overlap of a `oneOf` is known only if its members were
/// paired.
fn admits_null(schema: &Map<String, Value>) -> bool {
    if schema.get("nullable") == Some(&Value::Bool(true)) {
        return true;
    }
    let rejects = |but: &str| {
        NULL_REJECTING
            .iter()
            .any(|key| *key != but && schema.contains_key(*key))
    };
    let alone = |member: &Option<Member>| member.is_some_and(|member| !member.may_overlap);
    has_null_branch(schema, "anyOf", |_| true) && !rejects("")
        || has_null_branch(schema, "oneOf", alone)
            && (!schema.contains_key("anyOf") || has_null_branch(schema, "anyOf", |_| true))
            && !rejects("oneOf")
}

/// Whether `schema` may admit `null` through a `oneOf` branch that only it
/// writes (`NullBranch.lean`'s `weak`). `oneOf: [X, {"type": "null"}]` admits
/// `null` unless `X` does too, which could not be ruled out. So the `nullable`
/// keyword cannot be rated either way, and it need not be: the walk reports
/// that branch, or the whole `oneOf` when `other` has none, which is never
/// Non-breaking (`NullBranch.weak_skip_is_reported`). Nothing else in `schema`
/// may reject `null`.
fn may_admit_null(schema: &Map<String, Value>, other: &Map<String, Value>) -> bool {
    let one_sided = |member: &Option<Member>| {
        member.is_some_and(|member| matches!(member.place, Place::Old(_) | Place::New(_)))
    };
    (!other.contains_key("oneOf") && has_null_branch(schema, "oneOf", |_| true)
        || has_null_branch(schema, "oneOf", one_sided))
        && (!schema.contains_key("anyOf") || has_null_branch(schema, "anyOf", |_| true))
        && !NULL_REJECTING
            .iter()
            .any(|key| *key != "oneOf" && schema.contains_key(*key))
}

/// Whether `key` (`anyOf`/`oneOf`) has a branch that is `{"type": "null"}`, and
/// whose place in an aligned list `fits`.
fn has_null_branch(
    schema: &Map<String, Value>,
    key: &str,
    fits: impl Fn(&Option<Member>) -> bool,
) -> bool {
    let branches = schema.get(key).map(|list| members(key, list));
    let mut branches = branches.into_iter().flatten();
    branches.any(|(member, branch)| fits(&member) && is_null_type(branch))
}

pub(crate) fn is_null_type(branch: &Value) -> bool {
    // Annotations beside `type` assert nothing. The legacy path strips them
    // before the walk (`canonicalize_schema_value`); the v2 type facts keep
    // `deprecated`, and must read the branch the same way.
    matches!(branch, Value::Object(map)
        if map.get("type") == Some(&Value::String("null".into()))
            && map.keys().all(|key| key == "type" || is_annotation(key)))
}

pub(crate) fn is_annotation(key: &str) -> bool {
    key.starts_with("x-") || crate::utils::ANNOTATION_KEYS.contains(&key)
}

/// Set difference for `required`/`enum`: members only in `old` are `Removed`,
/// members only in `new` are `Added`, each addressed as `<path>/<member>`.
/// Membership is [`values_equal`], so `enum: [1]` → `[1.0]` moves nothing.
fn diff_sets(old: &Value, new: &Value, path: &mut String, out: &mut Vec<ValueChange>) {
    let old_items: Vec<&Value> = old.as_array().into_iter().flatten().collect();
    let new_items: Vec<&Value> = new.as_array().into_iter().flatten().collect();
    diff_members(&old_items, &new_items, path, out);
}

fn diff_members(
    old_items: &[&Value],
    new_items: &[&Value],
    path: &mut String,
    out: &mut Vec<ValueChange>,
) {
    for item in old_items
        .iter()
        .filter(|item| !new_items.iter().any(|other| values_equal(item, other)))
    {
        let mark = push_segment(path, &set_element_segment(item));
        out.push(ValueChange::new(
            path.as_str(),
            ValueChangeKind::Removed((*item).clone()),
        ));
        path.truncate(mark);
    }
    for item in new_items
        .iter()
        .filter(|item| !old_items.iter().any(|other| values_equal(item, other)))
    {
        let mark = push_segment(path, &set_element_segment(item));
        out.push(ValueChange::new(
            path.as_str(),
            ValueChangeKind::Added((*item).clone()),
        ));
        path.truncate(mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::test_support::{added, changed, removed, request, response};
    use crate::diff::value_changes;
    use serde_json::json;

    // ── diff_values ──────────────────────────────────────────────────────

    #[test]
    fn diff_values_reports_object_keys_added_removed_changed() {
        let changes = value_changes(
            &json!({"a": 1, "b": {"c": "x"}, "d": true}),
            &json!({"a": 1, "b": {"c": "y"}, "e": null}),
        );
        assert_eq!(
            changes,
            vec![
                changed("/b/c", json!("x"), json!("y")),
                removed("/d", json!(true)),
                added("/e", Value::Null),
            ]
        );
    }

    #[test]
    fn diff_values_compares_generic_arrays_by_index() {
        let changes = value_changes(
            &json!({"allOf": [{"type": "object"}, {"type": "string"}]}),
            &json!({"allOf": [{"type": "object"}, {"type": "integer"}, {"format": "x"}]}),
        );
        assert_eq!(
            changes,
            vec![
                changed("/allOf/1/type", json!("string"), json!("integer")),
                added("/allOf/2", json!({"format": "x"})),
            ]
        );

        let shorter = value_changes(&json!({"oneOf": [1, 2]}), &json!({"oneOf": [1]}));
        assert_eq!(shorter, vec![removed("/oneOf/1", json!(2))]);
    }

    #[test]
    fn diff_values_compares_required_as_a_set() {
        let changes = value_changes(
            &json!({"required": ["a", "b"]}),
            &json!({"required": ["b", "c"]}),
        );
        assert_eq!(
            changes,
            vec![
                removed("/required/a", json!("a")),
                added("/required/c", json!("c")),
            ]
        );
    }

    #[test]
    fn diff_values_treats_missing_required_as_empty_set() {
        assert_eq!(
            value_changes(
                &json!({"type": "object"}),
                &json!({"type": "object", "required": ["a"]})
            ),
            vec![added("/required/a", json!("a"))]
        );
        assert_eq!(
            value_changes(&json!({"required": ["a"]}), &json!({})),
            vec![removed("/required/a", json!("a"))]
        );
    }

    /// #261: `enum: [v]` and `const: v` admit the same values, so swapping
    /// one for the other (or writing both) is no change in either direction.
    #[test]
    fn enum_and_const_naming_one_value_set_are_the_same_assertion() {
        let spellings = [
            json!({"type": "string", "enum": ["sip"]}),
            json!({"type": "string", "const": "sip"}),
            json!({"type": "string", "enum": ["sip"], "const": "sip"}),
            json!({"type": "string", "enum": ["sip", "tcp"], "const": "sip"}),
        ];
        for old in &spellings {
            for new in &spellings {
                assert_eq!(value_changes(old, new), vec![], "{old} -> {new}");
            }
        }
        // Numbers are members by value, and `null` is a value.
        assert_eq!(
            value_changes(&json!({"enum": [1]}), &json!({"const": 1.0})),
            vec![]
        );
        assert_eq!(
            value_changes(&json!({"enum": [null]}), &json!({"const": null})),
            vec![]
        );
    }

    /// When the keywords differ and the value sets differ too, the change is
    /// reported as the `enum` members that moved, with the `enum` verdicts.
    #[test]
    fn enum_and_const_naming_different_value_sets_report_members() {
        let narrowed = value_changes(&json!({"enum": ["a", "b"]}), &json!({"const": "a"}));
        assert_eq!(narrowed, vec![removed("/enum/b", json!("b"))]);
        assert_eq!(request(narrowed[0].clone()), Severity::Breaking);
        assert_eq!(response(narrowed[0].clone()), Severity::NonBreaking);

        let widened = value_changes(&json!({"const": "a"}), &json!({"enum": ["a", "b"]}));
        assert_eq!(widened, vec![added("/enum/b", json!("b"))]);
        assert_eq!(request(widened[0].clone()), Severity::NonBreaking);

        assert_eq!(
            value_changes(&json!({"enum": ["a"]}), &json!({"const": "b"})),
            vec![removed("/enum/a", json!("a")), added("/enum/b", json!("b"))]
        );
        // A `const` that contradicts its `enum` admits nothing.
        assert_eq!(
            value_changes(
                &json!({"enum": ["a"]}),
                &json!({"enum": ["a"], "const": "b"})
            ),
            vec![removed("/enum/a", json!("a"))]
        );
    }

    /// The same keywords on both sides keep their own rows: the value-set rule
    /// only applies when one side spells the set with a different keyword.
    #[test]
    fn enum_and_const_rows_are_unchanged_when_the_keywords_match() {
        assert_eq!(
            value_changes(&json!({"const": "a"}), &json!({"const": "b"})),
            vec![changed("/const", json!("a"), json!("b"))]
        );
        assert_eq!(
            value_changes(
                &json!({"type": "string"}),
                &json!({"type": "string", "const": "a"})
            ),
            vec![added("/const", json!("a"))]
        );
        assert_eq!(
            value_changes(
                &json!({"type": "string"}),
                &json!({"type": "string", "enum": ["a"]})
            ),
            vec![added("/enum", json!(["a"]))]
        );
        // Not a schema position: a property named `enum` or `const` is a field.
        assert_eq!(
            value_changes(
                &json!({"properties": {"enum": {"type": "string"}}}),
                &json!({"properties": {"const": {"type": "string"}}})
            ),
            vec![
                removed("/properties/enum", json!({"type": "string"})),
                added("/properties/const", json!({"type": "string"}))
            ]
        );
        // A reference inside the value is compared as written.
        let reference = json!({"$ref": "#/components/schemas/V"});
        assert_eq!(
            value_changes(&json!({"enum": [reference]}), &json!({"const": reference})),
            vec![
                removed("/enum", json!([reference])),
                added("/const", reference.clone())
            ]
        );
    }

    /// #266: `nullable: true` beside `allOf` becomes a `{"type": "null"}`
    /// branch of `anyOf`/`oneOf` in OpenAPI 3.1. Both sides admit `null`, so
    /// the `nullable` keyword itself reports nothing.
    #[test]
    fn nullable_moved_into_a_null_branch_is_not_a_nullability_change() {
        let wrapper = json!({"nullable": true, "allOf": [{"type": "string"}]});
        let branches = json!({"anyOf": [{"type": "string"}, {"type": "null"}]});
        for (old, new) in [(&wrapper, &branches), (&branches, &wrapper)] {
            let changes = value_changes(old, new);
            assert!(
                changes.iter().all(|change| change.pointer != "/nullable"),
                "{old} -> {new}: {changes:?}"
            );
            assert_eq!(changes.len(), 2, "the composition rewrite stays for review");
        }
    }

    /// A sibling keyword that can still reject `null` voids the branch as a
    /// witness (`NullBranch.firstRule_unsound`): `type: string` beside the
    /// `anyOf` refuses `null`, so the removal is real and stays Breaking.
    #[test]
    fn a_null_branch_beside_a_rejecting_keyword_is_no_witness() {
        let removed_nullable = removed("/nullable", json!(true));
        let old = json!({"type": "string", "nullable": true});
        for sibling in [
            json!({"type": "string"}),
            json!({"enum": ["a"]}),
            json!({"const": "a"}),
            json!({"allOf": [{"type": "string"}]}),
            json!({"oneOf": [{"type": "string"}]}),
            json!({"not": {"type": "null"}}),
            json!({"$ref": ""}),
            json!({"if": {"type": "null"}}),
        ] {
            let mut new = json!({"anyOf": [{"minLength": 1}, {"type": "null"}]});
            new.as_object_mut()
                .unwrap()
                .extend(sibling.as_object().unwrap().clone());
            let changes = value_changes(&old, &new);
            assert!(changes.contains(&removed_nullable), "{new}: {changes:?}");
        }
        // The same `oneOf` on both sides leaves no record to stand for the
        // `nullable` change, so its own row applies.
        let one_of = json!({"oneOf": [{}, {"type": "null"}]});
        let mut nullable_one_of = one_of.clone();
        nullable_one_of["nullable"] = json!(true);
        assert_eq!(
            value_changes(&nullable_one_of, &one_of),
            vec![removed_nullable.clone()]
        );
        // A keyword that only constrains another type lets `null` through.
        let harmless = json!({"minLength": 1, "anyOf": [{"type": "string"}, {"type": "null"}]});
        assert!(!value_changes(&old, &harmless).contains(&removed_nullable));
    }

    /// `oneOf: [X, {"type": "null"}]` admits `null` unless `X` does too, which
    /// is not known here. When only one side writes the `oneOf`, the
    /// `nullable` keyword is not rated: the `/oneOf` record is reported and is
    /// Review in both directions, so the rewrite is neither Breaking nor
    /// silent.
    #[test]
    fn nullable_moved_into_a_one_sided_one_of_branch_is_left_to_review() {
        let wrapper = json!({"nullable": true, "allOf": [{"type": "string"}]});
        let branches = json!({"oneOf": [{"type": "string"}, {"type": "null"}]});
        for (old, new) in [(&wrapper, &branches), (&branches, &wrapper)] {
            let changes = value_changes(old, new);
            assert!(changes.iter().all(|change| change.pointer != "/nullable"));
            let one_of = changes
                .iter()
                .find(|change| change.pointer == "/oneOf")
                .expect("the one-sided oneOf is reported whole");
            assert_eq!(request(one_of.clone()), Severity::Review);
            assert_eq!(response(one_of.clone()), Severity::Review);
        }
    }

    /// Without a branch that admits `null`, or with `nullable: false`, the
    /// `nullable` row still applies.
    #[test]
    fn nullable_removed_without_a_null_branch_is_still_reported() {
        let wrapper = json!({"nullable": true, "allOf": [{"type": "string"}]});
        let removed_nullable = removed("/nullable", json!(true));
        for new in [
            json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
            json!({"anyOf": [{"type": "string"}, {"type": "null", "minLength": 1}]}),
            json!({"allOf": [{"type": "string"}]}),
        ] {
            let changes = value_changes(&wrapper, &new);
            assert!(changes.contains(&removed_nullable), "{new}: {changes:?}");
        }
        assert_eq!(request(removed_nullable), Severity::Breaking);
        let not_nullable = json!({"nullable": false, "allOf": [{"type": "string"}]});
        let changes = value_changes(
            &not_nullable,
            &json!({"anyOf": [{"type": "string"}, {"type": "null"}]}),
        );
        assert!(changes.contains(&removed("/nullable", json!(false))));
    }

    #[test]
    fn diff_values_treats_missing_properties_as_empty_map() {
        assert_eq!(
            value_changes(
                &json!({"type": "object"}),
                &json!({"type": "object", "properties": {"name": {"type": "string"}}})
            ),
            vec![added("/properties/name", json!({"type": "string"}))]
        );
        assert_eq!(
            value_changes(
                &json!({"properties": {"a": {}, "b": {}}}),
                &json!({"type": "object"})
            ),
            vec![
                removed("/properties/a", json!({})),
                removed("/properties/b", json!({})),
                added("/type", json!("object")),
            ]
        );
    }

    #[test]
    fn diff_values_compares_enum_as_a_set_with_non_string_members() {
        let changes = value_changes(
            &json!({"properties": {"n": {"enum": [1, 2]}}}),
            &json!({"properties": {"n": {"enum": [2, 3]}}}),
        );
        assert_eq!(
            changes,
            vec![
                removed("/properties/n/enum/1", json!(1)),
                added("/properties/n/enum/3", json!(3)),
            ]
        );
    }

    #[test]
    fn diff_values_reports_one_sided_enum_whole() {
        // A missing `enum` allows every value, so losing or gaining the
        // keyword is one change at `/enum`, not per-member removals/additions.
        assert_eq!(
            value_changes(
                &json!({"properties": {"s": {"type": "string", "enum": ["a", "b"]}}}),
                &json!({"properties": {"s": {"type": "string"}}}),
            ),
            vec![removed("/properties/s/enum", json!(["a", "b"]))]
        );
        assert_eq!(
            value_changes(
                &json!({"type": "string"}),
                &json!({"type": "string", "enum": ["a"]})
            ),
            vec![added("/enum", json!(["a"]))]
        );
    }

    #[test]
    fn diff_values_escapes_pointer_tokens() {
        let changes = value_changes(
            &json!({"properties": {"a/b": {"type": "string"}}}),
            &json!({"properties": {}}),
        );
        assert_eq!(
            changes,
            vec![removed("/properties/a~1b", json!({"type": "string"}))]
        );
    }

    #[test]
    fn diff_values_reports_nothing_for_equal_values() {
        let value =
            json!({"type": "object", "required": ["a"], "properties": {"a": {"type": "x"}}});
        assert!(value_changes(&value, &value).is_empty());
    }

    #[test]
    fn diff_values_keyword_semantics_resume_inside_a_field_named_like_a_keyword() {
        // Under `/properties/required` we are back in a schema, so *its*
        // `required` array is a set again.
        let changes = value_changes(
            &json!({"properties": {"required": {"type": "object", "required": ["a"]}}}),
            &json!({"properties": {"required": {"type": "object", "required": ["a", "b"]}}}),
        );
        assert_eq!(
            changes,
            vec![added("/properties/required/required/b", json!("b"))]
        );
        assert_eq!(locate(&changes[0].pointer), Location::RequiredElement);
    }

    #[test]
    fn diff_values_does_not_apply_set_semantics_outside_schema_positions() {
        // `default` is opaque: an array under it is compared by index even when
        // it is keyed `required` or `enum` further down.
        let changes = value_changes(
            &json!({"default": {"required": ["a", "b"]}}),
            &json!({"default": {"required": ["b", "a"]}}),
        );
        assert_eq!(
            changes,
            vec![
                changed("/default/required/0", json!("a"), json!("b")),
                changed("/default/required/1", json!("b"), json!("a")),
            ]
        );
    }

    // ── locate ───────────────────────────────────────────────────────────

    #[test]
    fn locate_distinguishes_keywords_from_property_names() {
        assert_eq!(locate("/type"), Location::Type);
        assert_eq!(locate("/properties/type"), Location::Property);
        assert_eq!(locate("/properties/type/type"), Location::Type);
        assert_eq!(locate("/items/type"), Location::Type);
        assert_eq!(locate("/allOf/0/type"), Location::Type);
        assert_eq!(locate("/allOf/0"), Location::Conjunct);
        assert_eq!(locate("/anyOf/0"), Location::Alternative);
        assert_eq!(locate("/properties/a/oneOf/12"), Location::Alternative);
        assert_eq!(locate("/properties/anyOf"), Location::Property);
        for whole in ["/allOf", "/anyOf", "/oneOf", "/anyOf/x", "/default/anyOf/0"] {
            assert_eq!(locate(whole), Location::Other, "{whole}");
        }
        assert_eq!(locate("/required/x"), Location::RequiredElement);
        assert_eq!(locate("/properties/required"), Location::Property);
        assert_eq!(locate("/properties/s/enum/a"), Location::EnumElement);
        assert_eq!(locate("/properties/s/enum"), Location::Enum);
        assert_eq!(locate("/properties/enum"), Location::Property);
        assert!(under_not("/not"));
        assert!(under_not("/properties/a/not/enum/x"));
        assert!(under_not("/allOf/0/not/type"));
        assert!(!under_not("/properties/not"));
        assert!(!under_not("/properties/not/type"));
        assert!(!under_not("/notes"));
        assert_eq!(
            locate("/additionalProperties"),
            Location::AdditionalProperties
        );
        assert_eq!(locate("/additionalProperties/type"), Location::Type);
        assert_eq!(locate("/nullable"), Location::Nullable);
        assert_eq!(locate("/format"), Location::Other);
        assert_eq!(locate("/default/type"), Location::Other);
        assert_eq!(locate("/const"), Location::Const);
        assert_eq!(locate("/properties/a/const"), Location::Const);
        assert_eq!(locate("/properties/const"), Location::Property);
        assert_eq!(locate("/const/x"), Location::Other);
        assert_eq!(locate("/prefixItems/0/type"), Location::Type);
        assert_eq!(locate("/prefixItems/0"), Location::Other);
        assert_eq!(locate("/prefixItems"), Location::Other);
        assert_eq!(locate(""), Location::Other);
    }

    // ── positions, numbers and assertion classes (#167) ────────────────

    #[test]
    fn is_index_is_a_digit_run() {
        for index in ["0", "10", "000"] {
            assert!(is_index(index), "{index}");
        }
        for other in ["", "not", "+5", " 5", "1.0"] {
            assert!(!is_index(other), "{other}");
        }
        for pointer in ["/allOf/not", "/allOf/items", "/prefixItems/x"] {
            assert!(!schema_position(pointer), "{pointer}");
        }
        for pointer in ["", "/allOf/0", "/anyOf/0/not", "/prefixItems/0"] {
            assert!(schema_position(pointer), "{pointer}");
        }
    }

    #[test]
    fn numbers_equal_mathematically() {
        assert!(values_equal(&json!(1), &json!(1.0)));
        assert!(values_equal(&json!(100), &json!(1e2)));
        // Where a float cannot tell two numbers apart, or holds neither.
        let equal = |a: &str, b: &str| {
            let [a, b] = [a, b].map(|text| serde_json::from_str(text).unwrap());
            values_equal(&a, &b)
        };
        for (a, b, same) in [
            ("0.1234567890123456789", "0.1234567890123456780", false),
            ("18446744073709551620", "18446744073709551617", false),
            ("18446744073709551620", "1844674407370955162e1", true),
            ("1.0000000000000001", "1", false),
            ("-0.0", "0", true),
            ("-0.10", "-1E-1", true),
            ("1e400", "10e399", true),
            ("1e400", "1e401", false),
            ("1e99999999999999999999", "1e99999999999999999998", false),
        ] {
            assert_eq!(equal(a, b), same, "{a} {b}");
            assert_eq!(equal(b, a), same, "{b} {a}");
        }
        assert!(!values_equal(&json!(1.5), &json!(1)));
        assert!(values_equal(
            &json!({"a": [1, 2.5]}),
            &json!({"a": [1.0, 2.50]})
        ));
    }

    #[test]
    fn enum_float_respelling_is_not_a_change() {
        assert!(value_changes(&json!({"enum": [1, 2]}), &json!({"enum": [1.0, 2]})).is_empty());
        assert!(value_changes(&json!({"default": 1}), &json!({"default": 1.0})).is_empty());
        assert!(value_changes(&json!({"const": 1}), &json!({"const": 1.0})).is_empty());
    }

    #[test]
    fn assertion_classes() {
        for value in [
            json!(true),
            json!({}),
            json!({"default": 1}),
            json!({"format": "date"}),
        ] {
            assert_eq!(assertion(&value), Assertion::Any, "{value}");
        }
        for value in [
            json!(false),
            json!({"not": {}}),
            json!({"not": true}),
            json!({"not": {"default": 1}}),
        ] {
            assert_eq!(assertion(&value), Assertion::Never, "{value}");
        }
        for value in [
            json!({"type": "string"}),
            json!({"contentEncoding": "base64"}),
            json!({"not": false}),
            json!({"not": {"not": {}}}),
        ] {
            assert_eq!(assertion(&value), Assertion::Constraint, "{value}");
        }
    }

    #[test]
    fn assertion_equivalent_forms_report_nothing() {
        assert!(
            value_changes(
                &json!({"properties": {"a": true}}),
                &json!({"properties": {"a": {}}})
            )
            .is_empty()
        );
        assert!(
            value_changes(
                &json!({"properties": {"a": false}}),
                &json!({"properties": {"a": {"not": {}}}})
            )
            .is_empty()
        );
        assert!(
            value_changes(
                &json!({"properties": {"a": {"not": {}}}}),
                &json!({"properties": {"a": {"not": {"default": 5}}}})
            )
            .is_empty()
        );
    }

    #[test]
    fn additional_properties_true_to_empty_reports_nothing() {
        assert!(
            value_changes(
                &json!({"additionalProperties": true}),
                &json!({"additionalProperties": {}})
            )
            .is_empty()
        );
        assert!(
            value_changes(
                &json!({"additionalProperties": {}}),
                &json!({"additionalProperties": true})
            )
            .is_empty()
        );
    }

    #[test]
    fn class_payloads_are_as_written_at_every_depth() {
        let nested = value_changes(
            &json!({"properties": {"a": {"items": true}}}),
            &json!({"properties": {"a": {"items": false}}}),
        );
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].pointer, "/properties/a/items");
        assert_eq!(
            nested[0].kind,
            ValueChangeKind::Changed {
                old: json!(true),
                new: json!(false)
            }
        );
        let root_removed = value_changes(&json!(true), &Value::Null);
        assert_eq!(
            root_removed[0].kind,
            ValueChangeKind::Changed {
                old: json!(true),
                new: Value::Null
            }
        );
        let root_added = value_changes(&Value::Null, &json!(true));
        assert_eq!(
            root_added[0].kind,
            ValueChangeKind::Changed {
                old: Value::Null,
                new: json!(true)
            }
        );
    }

    #[test]
    fn boolean_spelling_does_not_change_the_record() {
        use crate::diff::test_support::request;

        // `true` -> `{"default": 1}` and `{}` -> `{"default": 1}` produce the
        // same pointer and verdict (both Review at `/default`).
        let from_true = value_changes(
            &json!({"properties": {"a": true}}),
            &json!({"properties": {"a": {"default": 1}}}),
        );
        let from_empty = value_changes(
            &json!({"properties": {"a": {}}}),
            &json!({"properties": {"a": {"default": 1}}}),
        );
        assert_eq!(from_true, from_empty);
        assert_eq!(from_true.len(), 1);
        assert_eq!(from_true[0].pointer, "/properties/a/default");
        assert_eq!(request(from_true[0].clone()), Severity::Review);

        // `true` -> `{"type": "string"}` and `{}` -> `{"type": "string"}` are
        // both Breaking at `/type`.
        let from_true = value_changes(
            &json!({"properties": {"a": true}}),
            &json!({"properties": {"a": {"type": "string"}}}),
        );
        let from_empty = value_changes(
            &json!({"properties": {"a": {}}}),
            &json!({"properties": {"a": {"type": "string"}}}),
        );
        assert_eq!(from_true, from_empty);
        assert_eq!(from_true.len(), 1);
        assert_eq!(from_true[0].pointer, "/properties/a/type");
        assert_eq!(request(from_true[0].clone()), Severity::Breaking);
    }

    #[test]
    fn assertion_ignores_value_positions() {
        // A boolean in a value position stays data.
        let default_bool = value_changes(
            &json!({"properties": {"a": {"default": true}}}),
            &json!({"properties": {"a": {"default": false}}}),
        );
        assert_eq!(
            default_bool,
            vec![changed("/properties/a/default", json!(true), json!(false))]
        );
        assert_eq!(request(default_bool[0].clone()), Severity::Review);
        assert_eq!(response(default_bool[0].clone()), Severity::Review);

        let default_object = value_changes(&json!({"default": true}), &json!({"default": {}}));
        assert_eq!(
            default_object,
            vec![changed("/default", json!(true), json!({}))]
        );
        assert_eq!(request(default_object[0].clone()), Severity::Review);
        assert_eq!(response(default_object[0].clone()), Severity::Review);

        // The `const` keyword removed is its own keyword row (Non-breaking in
        // requests, Review in responses), not a boolean-schema class change.
        let const_removed = value_changes(&json!({"const": true}), &json!({}));
        assert_eq!(const_removed, vec![removed("/const", json!(true))]);
        assert_eq!(request(const_removed[0].clone()), Severity::NonBreaking);
        assert_eq!(response(const_removed[0].clone()), Severity::Review);

        // `enum` members are compared by text: one removed (Breaking) and one
        // added (Non-breaking) in requests.
        let enum_values = value_changes(&json!({"enum": [true, 1]}), &json!({"enum": [{}, 1]}));
        assert_eq!(
            enum_values,
            vec![
                removed("/enum/true", json!(true)),
                added("/enum/{}", json!({})),
            ]
        );
        assert_eq!(request(enum_values[0].clone()), Severity::Breaking);
        assert_eq!(request(enum_values[1].clone()), Severity::NonBreaking);
    }

    #[test]
    fn schema_position_agrees_with_the_walk() {
        let schema = |leaf: &str, boolean: bool| {
            json!({
                "type": "object",
                "properties": {"p": boolean},
                "patternProperties": {"^x": boolean},
                "items": boolean,
                "prefixItems": [boolean, boolean],
                "allOf": [boolean],
                "oneOf": [boolean],
                "anyOf": [boolean],
                "not": boolean,
                "additionalProperties": boolean,
                "required": [leaf],
                "enum": [leaf],
                "const": leaf,
                "$defs": {"d": {"type": leaf}},
                "definitions": {"e": {"type": leaf}},
                "if": {"type": leaf},
                "then": {"type": leaf},
                "else": {"type": leaf},
                "dependentSchemas": {"a": {"type": leaf}},
                "contains": {"type": leaf},
                "propertyNames": {"type": leaf},
                "contentSchema": {"type": leaf},
                "unevaluatedProperties": {"type": leaf},
                "unevaluatedItems": {"type": leaf}
            })
        };
        let old = schema("a", true);
        let new = schema("b", false);
        let changes = value_changes(&old, &new);
        assert!(!changes.is_empty());
        let mut saw_schema = false;
        let mut saw_non_schema = false;
        for change in &changes {
            let mut node = Node::Schema;
            for segment in change.pointer.split('/').skip(1) {
                let segment = decode_json_pointer_token(segment);
                node = node.child(&segment);
            }
            let is_schema = node == Node::Schema;
            assert_eq!(
                schema_position(&change.pointer),
                is_schema,
                "pointer {} reached {:?}",
                change.pointer,
                node
            );
            saw_schema |= is_schema;
            saw_non_schema |= !is_schema;
        }
        assert!(saw_schema && saw_non_schema);
    }

    #[cfg(feature = "openapi")]
    #[test]
    fn schema_grammar_consumers_agree() {
        // The 23 schema-valued keys of work-breakdown §2.4, with the role each
        // of the six consumers gives it. Deliberate differences are pinned:
        // the comparison walk treats applicators as opaque (#186), the
        // deprecation-pointer test and canonicalisation descend into them, and
        // `--schema-field` supports only the selectable subtree keywords.
        let table: [(&str, &str, &str, &str, &str, &str, &str); 23] = [
            (
                "prefixItems",
                "list",
                "container",
                "list",
                "list",
                "list",
                "list",
            ),
            (
                "items", "schema", "schema", "schema", "schema", "schema", "schema",
            ),
            (
                "additionalProperties",
                "schema",
                "schema",
                "schema",
                "schema",
                "schema",
                "schema",
            ),
            (
                "not", "schema", "schema", "schema", "opaque", "schema", "schema",
            ),
            ("properties", "map", "container", "map", "map", "map", "map"),
            (
                "patternProperties",
                "map",
                "container",
                "map",
                "map",
                "map",
                "map",
            ),
            ("allOf", "list", "container", "list", "list", "list", "list"),
            ("oneOf", "list", "container", "list", "list", "list", "list"),
            ("anyOf", "list", "container", "list", "list", "list", "list"),
            ("required", "set", "set", "opaque", "opaque", "set", "set"),
            ("enum", "set", "set", "opaque", "opaque", "set", "set"),
            (
                "const", "opaque", "opaque", "opaque", "opaque", "opaque", "opaque",
            ),
            ("$defs", "opaque", "opaque", "map", "opaque", "map", "map"),
            (
                "definitions",
                "opaque",
                "opaque",
                "map",
                "opaque",
                "map",
                "map",
            ),
            (
                "if", "opaque", "opaque", "schema", "opaque", "schema", "schema",
            ),
            (
                "then", "opaque", "opaque", "schema", "opaque", "schema", "schema",
            ),
            (
                "else", "opaque", "opaque", "schema", "opaque", "schema", "schema",
            ),
            (
                "dependentSchemas",
                "opaque",
                "opaque",
                "map",
                "opaque",
                "map",
                "map",
            ),
            (
                "contains", "opaque", "opaque", "schema", "opaque", "schema", "schema",
            ),
            (
                "propertyNames",
                "opaque",
                "opaque",
                "schema",
                "opaque",
                "schema",
                "schema",
            ),
            (
                "contentSchema",
                "opaque",
                "opaque",
                "schema",
                "opaque",
                "schema",
                "schema",
            ),
            (
                "unevaluatedProperties",
                "opaque",
                "opaque",
                "schema",
                "opaque",
                "schema",
                "schema",
            ),
            (
                "unevaluatedItems",
                "opaque",
                "opaque",
                "schema",
                "opaque",
                "schema",
                "schema",
            ),
        ];
        let node_role = |key: &str| match Node::Schema.child(key) {
            Node::PropertyMap => "map",
            Node::SchemaList(_) => "list",
            Node::Schema => "schema",
            Node::Set(_) => "set",
            Node::Opaque => "opaque",
        };
        for (key, node, resolve, pointers, selection, canonical, semantic) in table {
            assert_eq!(node_role(key), node, "Node::child({key})");
            assert_eq!(
                crate::resolve::schema_key_role(key),
                resolve,
                "Role::child({key})"
            );
            assert_eq!(
                crate::contract::openapi::schema_key_role(key),
                pointers,
                "is_schema_keyword_pointer({key})"
            );
            assert_eq!(
                crate::markdown::schema_selection::schema_key_role(key),
                selection,
                "schema_selection({key})"
            );
            assert_eq!(
                crate::utils::schema_key_role(key),
                canonical,
                "canonicalisation({key})"
            );
            assert_eq!(
                crate::contract::schema_key_role(key),
                semantic,
                "semantic_attributes({key})"
            );
        }
    }

    #[test]
    fn canonical_form_is_grammar_aware() {
        assert_eq!(
            canonical_assertion(
                Node::Schema,
                &json!({"items": true, "default": true, "const": true})
            )
            .into_owned(),
            json!({"items": {}, "default": true, "const": true})
        );
        assert_eq!(
            canonical_assertion(Node::Set(Location::EnumElement), &json!([true, false]))
                .into_owned(),
            json!([true, false])
        );
        assert_eq!(
            canonical_assertion(Node::Schema, &json!({"not": {"not": {}}})).into_owned(),
            json!({"not": {"not": {}}})
        );
    }
}
