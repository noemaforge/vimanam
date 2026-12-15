//! The source schema model and its OpenAPI 3.1 normalisation.

use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::spec::sorted_extensions;

/// Policy for extra properties of an object schema.
#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(untagged)]
pub enum AdditionalProperties {
    /// Permit or forbid extra object properties.
    Bool(bool),
    /// Constrain extra object properties with a schema.
    Schema(Box<Schema>),
}

/// Deserializes an OpenAPI `type` as either a string (2.0/3.0) or an array of
/// strings (3.1, e.g. `["string", "null"]`). Array members are deduplicated in
/// spec order and kept, `"null"` included, as a ` | `-separated string;
/// [`Schema`]'s `Deserialize` then moves `"null"` into `nullable` (#166).
fn deserialize_optional_type<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum TypeField {
        Single(String),
        Multi(Vec<String>),
    }

    Ok(match Option::<TypeField>::deserialize(deserializer)? {
        None => None,
        Some(TypeField::Single(s)) => Some(s),
        Some(TypeField::Multi(types)) => {
            let mut members: Vec<String> = Vec::with_capacity(types.len());
            for member in types {
                if !members.contains(&member) {
                    members.push(member);
                }
            }
            if members.is_empty() {
                None
            } else {
                Some(members.join(TYPE_UNION_SEPARATOR))
            }
        }
    })
}

/// Separator between the members of a multi-type (`type: [...]`) schema in
/// [`Schema::schema_type`].
pub(crate) const TYPE_UNION_SEPARATOR: &str = " | ";

impl<'de> Deserialize<'de> for Schema {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let mut schema = Schema::deserialize(deserializer)?;
        schema.normalize_null_type();
        Ok(schema)
    }
}

impl Serialize for Schema {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        Schema::serialize(self, serializer)
    }
}

impl Schema {
    /// OpenAPI 3.1 spells nullability as a `"null"` member of a `type` array.
    /// Fold it into `nullable: true` so `["string", "null"]` reads, renders and
    /// diffs exactly like OAS 3.0 `type: string, nullable: true`. A lone
    /// `["null"]` stays the `null` type.
    fn normalize_null_type(&mut self) {
        let Some(schema_type) = &self.schema_type else {
            return;
        };
        if !schema_type.contains(TYPE_UNION_SEPARATOR) {
            return;
        }
        let members: Vec<&str> = schema_type.split(TYPE_UNION_SEPARATOR).collect();
        if !members.contains(&"null") {
            return;
        }
        let non_null: Vec<&str> = members.into_iter().filter(|t| *t != "null").collect();
        self.schema_type = Some(non_null.join(TYPE_UNION_SEPARATOR));
        self.nullable = Some(true);
    }
}

// `Default` is for constructing schemas in code (tests build partial schemas
// via `..Schema::default()`); serde does not consult it during deserialization
// — missing fields fall back to `Option`/empty-map defaults on their own.
/// A source schema with property order and unknown metadata preserved.
// The derives generate inherent `Schema::deserialize` / `serialize`
// (`remote = "Self"`); the trait impls above wrap them to normalise 3.1 types.
#[derive(Debug, Default, Deserialize, Serialize, Clone)]
#[serde(remote = "Self")]
pub struct Schema {
    /// Declared title.
    #[serde(rename = "title", skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Optional source description.
    #[serde(rename = "description", skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(
        rename = "type",
        default,
        deserialize_with = "deserialize_optional_type",
        skip_serializing_if = "Option::is_none"
    )]
    /// Type keyword. An OAS 3.1 type array keeps its non-`"null"` members in
    /// spec order joined by `" | "`; a `"null"` member sets [`Self::nullable`].
    pub schema_type: Option<String>,
    /// Optional format annotation such as `int64` or `date-time`.
    #[serde(rename = "format", skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// A `$ref` URI into the source specification.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Object properties in declaration order.
    #[serde(rename = "properties", skip_serializing_if = "Option::is_none")]
    pub properties: Option<IndexMap<String, Schema>>,
    /// Schema of each array item.
    #[serde(rename = "items", skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<Schema>>,
    /// Names of required object properties.
    #[serde(rename = "required", skip_serializing_if = "Option::is_none")]
    pub required: Option<Vec<String>>,
    /// Composition members that must all match.
    #[serde(rename = "allOf", skip_serializing_if = "Option::is_none")]
    pub all_of: Option<Vec<Schema>>,
    /// Composition members of which exactly one must match.
    #[serde(rename = "oneOf", skip_serializing_if = "Option::is_none")]
    pub one_of: Option<Vec<Schema>>,
    /// Composition members of which at least one must match.
    #[serde(rename = "anyOf", skip_serializing_if = "Option::is_none")]
    pub any_of: Option<Vec<Schema>>,
    /// Allowed values in declaration order.
    #[serde(rename = "enum", skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<serde_json::Value>>,
    /// Whether null is explicitly permitted.
    #[serde(rename = "nullable", skip_serializing_if = "Option::is_none")]
    pub nullable: Option<bool>,
    #[serde(
        rename = "additionalProperties",
        skip_serializing_if = "Option::is_none"
    )]
    /// Whether extra object properties are allowed, or their schema.
    pub additional_properties: Option<AdditionalProperties>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}
