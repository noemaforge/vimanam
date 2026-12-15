//! What a `$ref` names, and the schema-grammar role of the node it sits on.

use serde_json::{Map, Value};

use crate::utils::decode_json_pointer_token;

/// The component name a schema `$ref` points at, for the two forms the parser
/// collects into `ApiDocumentation::schemas`: `#/components/schemas/Name` and
/// `#/definitions/Name`. `None` for any other reference shape, which never
/// resolves.
pub(super) fn reference_name(reference: &str) -> Option<String> {
    reference_name_cow(reference).map(std::borrow::Cow::into_owned)
}

/// Borrowed variant of [`reference_name`]: avoids allocating when the pointer
/// token contains no `~` escape (the common case).
pub(super) fn reference_name_cow(reference: &str) -> Option<std::borrow::Cow<'_, str>> {
    reference
        .strip_prefix("#/components/schemas/")
        .or_else(|| reference.strip_prefix("#/definitions/"))
        .map(decode_json_pointer_token)
}

/// Keys whose values canonicalisation drops from a schema object; refs under
/// them are left as written.
const ANNOTATIONS: [&str; 5] = ["description", "title", "example", "examples", "deprecated"];

/// The schema-grammar role of a node while [`PairResolver::localize`] walks
/// it: the grammar `diff_values` and the severity table read (`value::Node`),
/// plus annotations.
///
/// Only a schema position treats a `$ref` object as a reference (an edge, or
/// a one-sided expansion). Outside the grammar (`default`, `const`, `enum`
/// and `required` members, `if`/`then`/`else`, `prefixItems`, tuple `items`,
/// `$defs`, `dependentSchemas`, unknown keywords, ...) a reference is not a
/// schema use the table can rate (#186): each side is inlined there as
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
                "properties" | "patternProperties" | "allOf" | "oneOf" | "anyOf" => Role::Container,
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

/// The component a `{"$ref": ...}` object names, when the reference has one of
/// the two component forms.
pub(super) fn component_ref(map: &Map<String, Value>) -> Option<String> {
    match map.get("$ref") {
        Some(Value::String(reference)) => reference_name(reference),
        _ => None,
    }
}

/// The keys beside `$ref` that change the merged schema (anything but
/// annotations): [`DocResolver::resolve`] lays them over the target.
pub(super) fn overlay_keys(map: &Map<String, Value>) -> impl Iterator<Item = &String> {
    map.keys().filter(|key| {
        *key != "$ref" && !key.starts_with("x-") && !ANNOTATIONS.contains(&key.as_str())
    })
}
