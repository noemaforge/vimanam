//! What a `$ref` names, and the schema-grammar role of the node it sits on.

use serde_json::{Map, Value};

use crate::diff::align::{NULL, types_of_keyword};
use crate::utils::decode_json_pointer_token;

/// The decoded tokens of a same-document `$ref` (`#/a~1b/c` is
/// `["a/b", "c"]`, `#/$defs//$defs/` keeps its empty tokens), `None` for a
/// reference that is not same-document (`other.json#/X`).
fn local_segments(reference: &str) -> Option<Vec<std::borrow::Cow<'_, str>>> {
    let rest = reference.strip_prefix("#/")?;
    Some(
        rest.split('/')
            .map(decode_json_pointer_token)
            .collect::<Vec<_>>(),
    )
}

/// Whether decoded pointer tokens are one of the two component-name forms:
/// `#/components/schemas/NAME` or `#/definitions/NAME` with a single token.
fn is_component_name(segments: &[std::borrow::Cow<'_, str>]) -> bool {
    matches!(segments, [a, b, _] if a == "components" && b == "schemas")
        || matches!(segments, [a, _] if a == "definitions")
}

/// The bare decoded name a `$ref` gives a **declared component**, `None` for a
/// local pointer and for a non-local reference. This is what the neutral
/// surface records as a `references` edge: a pointer target is not an entity,
/// so it has none (#167). `#/components/schemas/a~1b` is the component `a/b`
/// and records one; `#/components/schemas/a/b` is the pointer
/// `/components/schemas/a/b` and records none.
pub(crate) fn component_name(reference: &str) -> Option<std::borrow::Cow<'_, str>> {
    // Prefix first, so the hot path allocates nothing.
    let rest = reference.strip_prefix("#/")?;
    for prefix in ["components/schemas/", "definitions/"] {
        if let Some(name) = rest.strip_prefix(prefix) {
            return (!name.contains('/')).then(|| decode_json_pointer_token(name));
        }
    }
    None
}

/// The decoded tokens of a `$ref` that is a local pointer rather than a
/// component name, `None` for a component name and for a non-local reference
/// (#167). `parser::collect_pointer_targets` resolves these against the
/// document and keeps the ones that deserialise as a schema.
pub(crate) fn pointer_segments(reference: &str) -> Option<Vec<std::borrow::Cow<'_, str>>> {
    let segments = local_segments(reference)?;
    (!is_component_name(&segments)).then_some(segments)
}

/// The RFC 6901-encoded pointer text of a local pointer: each decoded token
/// re-encoded (`~` -> `~0`, `/` -> `~1`) and joined with `/` under a leading
/// `/` (`#/$defs/X` is `/$defs/X`; `#/$defs/a~1b` is `/$defs/a~1b`, distinct
/// from the nested pointer `#/$defs/a/b` -> `/$defs/a/b`). The encoded form is
/// also a valid native JSON Pointer into the input document (B-8).
pub(crate) fn pointer_text(segments: &[std::borrow::Cow<'_, str>]) -> String {
    let mut out = String::new();
    for segment in segments {
        out.push('/');
        out.push_str(&segment.replace('~', "~0").replace('/', "~1"));
    }
    out
}

/// The key a local `$ref` names: a declared component's bare decoded name
/// (`#/components/schemas/NAME`, `#/definitions/NAME`) when the remainder is
/// **one** token, or a local pointer's decoded text *including its leading
/// `/`* (`#/$defs/X` is `/$defs/X`) for any other `#/…` reference. `None` for
/// a non-local reference. The leading `/` keeps a pointer key disjoint from
/// every component name that contains no `/`; `schemas` is still consulted
/// first, so only a name that itself contains a `/` can shadow a pointer.
///
/// One leniency is removed deliberately: `#/components/schemas/a/b` is now the
/// pointer `/components/schemas/a/b`, not the component `a/b`. RFC 6901 makes
/// an unescaped `/` a token separator, so `a~1b` is the only spelling of that
/// component name — and reading the unescaped form as the name collided with
/// the escaped one, which means the same component.
pub(crate) fn reference_name(reference: &str) -> Option<String> {
    reference_name_cow(reference).map(std::borrow::Cow::into_owned)
}

/// Borrowed variant of [`reference_name`]: avoids allocating when the key is
/// a component name (the common case).
pub(super) fn reference_name_cow(reference: &str) -> Option<std::borrow::Cow<'_, str>> {
    if let Some(name) = component_name(reference) {
        return Some(name);
    }
    let segments = local_segments(reference)?;
    Some(std::borrow::Cow::Owned(pointer_text(&segments)))
}

/// Keys whose values canonicalisation drops from a schema object; refs under
/// them are left as written (the single list lives in `utils`).
use crate::utils::ANNOTATION_KEYS as ANNOTATIONS;

/// The schema-grammar role of a node while [`PairResolver::localize`] walks
/// it: the grammar `diff_values` and the severity table read (`value::Node`),
/// plus annotations.
///
/// Only a schema position treats a `$ref` object as a reference (an edge, or
/// a one-sided expansion). Outside the grammar (`default`, `const`, `enum`
/// and `required` members, `if`/`then`/`else`, tuple `items`, `$defs`,
/// `dependentSchemas`, unknown keywords, ...) a reference is not a schema use
/// the table can rate (#186): each side is inlined there as
/// [`DocResolver::resolve`] would, and compared as plain JSON at the use (or
/// the component) that holds it, where every change is Review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// A schema object (`Node::Schema`).
    Schema,
    /// A `properties`-like map or an `allOf`-like list: children are schemas
    /// (`Node::PropertyMap`, `Node::SchemaList`); the container itself is
    /// never a reference.
    Container,
    /// Outside the grammar (`Node::Opaque`): inlined.
    Value,
    /// A `required`/`enum` set (`Node::Set`): its members are values, kept
    /// as written; a member written the same on both sides that holds a
    /// reference is inlined per side and compared inside the member.
    Set,
    /// An annotation of a schema object: left as written (canonicalisation
    /// drops it).
    Annotation,
}

impl Role {
    pub(super) fn child(self, key: &str) -> Role {
        match self {
            Role::Schema => match key {
                "properties" | "patternProperties" | "allOf" | "oneOf" | "anyOf"
                | "prefixItems" => Role::Container,
                "items" | "additionalProperties" | "not" => Role::Schema,
                "required" | "enum" => Role::Set,
                _ if key.starts_with("x-") || ANNOTATIONS.contains(&key) => Role::Annotation,
                _ => Role::Value,
            },
            Role::Container => Role::Schema,
            Role::Set => Role::Value,
            Role::Value | Role::Annotation => self,
        }
    }
}

/// The role this consumer gives the value of `key` in a schema, for the
/// grammar-agreement test (`value::schema_grammar_consumers_agree`).
#[cfg(all(test, feature = "openapi"))]
pub(crate) fn schema_key_role(key: &str) -> &'static str {
    match Role::Schema.child(key) {
        Role::Schema => "schema",
        Role::Container => "container",
        Role::Set => "set",
        Role::Value => "opaque",
        Role::Annotation => "annotation",
    }
}

/// The component a `{"$ref": ...}` object names, when the reference has one of
/// the two component forms.
pub(crate) fn component_ref(map: &Map<String, Value>) -> Option<String> {
    match map.get("$ref") {
        Some(Value::String(reference)) => reference_name(reference),
        _ => None,
    }
}

/// Whether the keyword `key` of `map`, a schema that is a reference to something
/// declared, says nothing there: `nullable: false`. OpenAPI 3.0 ignores what is
/// beside a `$ref`, and 3.1 does not know the keyword, so it never overrides what
/// the target says about `null`. Wherever the comparison reads a schema, it leaves
/// this out (`siblings` in RefDiffRefs.lean). In data, such as an `enum` member,
/// it is a key like any other ([`super::doc::Reading`]).
pub(crate) fn is_idle(map: &Map<String, Value>, key: &str) -> bool {
    key == "nullable" && map.get(key) == Some(&Value::Bool(false))
}

/// Whether the schema `map`, a reference, has a `type` beside it that is not `null`, so
/// that a target's `nullable: true` does not hold there. `type: [string, "null"]` is
/// read as `type: string` with `nullable: true`, so `type` alone does not replace all
/// that the target's `type` said.
pub(super) fn excludes_null(map: &Map<String, Value>) -> bool {
    map.get("nullable") != Some(&Value::Bool(true))
        && map
            .get("type")
            .and_then(types_of_keyword)
            .is_some_and(|types| types & NULL == 0)
}

/// The keys beside `$ref` that are no annotations.
pub(super) fn sibling_keys(map: &Map<String, Value>) -> impl Iterator<Item = &String> {
    map.keys().filter(|key| {
        *key != "$ref" && !key.starts_with("x-") && !ANNOTATIONS.contains(&key.as_str())
    })
}

/// The keys beside `$ref` that change the merged schema (anything but
/// annotations and what [`is_idle`]).
pub(super) fn overlay_keys(map: &Map<String, Value>) -> impl Iterator<Item = &String> {
    sibling_keys(map).filter(|key| !is_idle(map, key))
}
