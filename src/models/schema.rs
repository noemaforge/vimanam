//! The source schema model and its OpenAPI 3.1 normalisation.

use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize, ser::SerializeStruct};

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

/// Deserialises a keyword whose value is *any* JSON value, `null` included,
/// keeping the keyword's presence: [`Option`]'s own `Deserialize` turns a
/// written `null` into `None`, which would drop `const: null` (JSVAL §6.1.3
/// allows it, and the docs promise it round-trips).
fn deserialize_present_value<'de, D>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(serde::Deserialize::deserialize(deserializer)?))
}

/// The typed OpenAPI 3.1 / JSON Schema 2020-12 keywords (#167). Boxed behind
/// [`Schema31Field`] on [`Schema`] so an ordinary schema pays one pointer
/// instead of fifteen inline `Option`s; every field is `None` when the document
/// writes none of these keywords.
#[derive(Debug, Default, Deserialize, Serialize, Clone)]
pub struct Schema31 {
    /// `const` (#167): the one instance value this schema admits. Any JSON
    /// value, `null` included, so it is not an `Option<Value>` deserialised
    /// the ordinary way (see [`deserialize_present_value`]).
    #[serde(
        rename = "const",
        default,
        deserialize_with = "deserialize_present_value",
        skip_serializing_if = "Option::is_none"
    )]
    pub const_value: Option<serde_json::Value>,
    /// `prefixItems` (#167): the positional schemas of a tuple.
    #[serde(rename = "prefixItems", skip_serializing_if = "Option::is_none")]
    pub prefix_items: Option<Vec<Schema>>,
    /// `patternProperties` (#167): pattern → schema, in declaration order.
    #[serde(rename = "patternProperties", skip_serializing_if = "Option::is_none")]
    pub pattern_properties: Option<IndexMap<String, Schema>>,
    /// `dependentRequired` (#167): property → names required with it.
    #[serde(rename = "dependentRequired", skip_serializing_if = "Option::is_none")]
    pub dependent_required: Option<IndexMap<String, Vec<String>>>,
    /// `not` (#167): the schema an instance must not validate against.
    #[serde(rename = "not", skip_serializing_if = "Option::is_none")]
    pub not: Option<Box<Schema>>,
    /// `if` (#167): the condition of a conditional application.
    #[serde(rename = "if", skip_serializing_if = "Option::is_none")]
    pub if_schema: Option<Box<Schema>>,
    /// `then` (#167): applied when `if` passes.
    #[serde(rename = "then", skip_serializing_if = "Option::is_none")]
    pub then_schema: Option<Box<Schema>>,
    /// `else` (#167): applied when `if` fails.
    #[serde(rename = "else", skip_serializing_if = "Option::is_none")]
    pub else_schema: Option<Box<Schema>>,
    /// `unevaluatedProperties` (#167): extra properties no other keyword
    /// evaluated, including through in-place applicators.
    #[serde(
        rename = "unevaluatedProperties",
        skip_serializing_if = "Option::is_none"
    )]
    pub unevaluated_properties: Option<AdditionalProperties>,
    /// `unevaluatedItems` (#167): array items no other keyword evaluated.
    #[serde(rename = "unevaluatedItems", skip_serializing_if = "Option::is_none")]
    pub unevaluated_items: Option<AdditionalProperties>,
    /// `contentEncoding` (#167): how a string's content is encoded.
    #[serde(rename = "contentEncoding", skip_serializing_if = "Option::is_none")]
    pub content_encoding: Option<String>,
    /// `contentMediaType` (#167): the media type of a string's content.
    #[serde(rename = "contentMediaType", skip_serializing_if = "Option::is_none")]
    pub content_media_type: Option<String>,
    /// `examples` (#167): sample instances. A semantic key, so it is kept
    /// (`example` is the deprecated 3.0 spelling and stays an annotation).
    /// Kept as any JSON value rather than a `Vec`: a real-world document writes
    /// an object here, and rejecting it would regress the corpus (B-1).
    #[serde(rename = "examples", skip_serializing_if = "Option::is_none")]
    pub examples: Option<serde_json::Value>,
    /// `exclusiveMinimum` (#167): a number in 3.1, a boolean modifier of
    /// `minimum` in 2.0/3.0. Kept as written, so both shapes survive.
    #[serde(rename = "exclusiveMinimum", skip_serializing_if = "Option::is_none")]
    pub exclusive_minimum: Option<serde_json::Value>,
    /// `exclusiveMaximum` (#167): see [`Self::exclusive_minimum`].
    #[serde(rename = "exclusiveMaximum", skip_serializing_if = "Option::is_none")]
    pub exclusive_maximum: Option<serde_json::Value>,
}

impl Schema31 {
    /// Whether every typed 3.1 keyword is unset.
    pub fn is_empty(&self) -> bool {
        self.const_value.is_none()
            && self.prefix_items.is_none()
            && self.pattern_properties.is_none()
            && self.dependent_required.is_none()
            && self.not.is_none()
            && self.if_schema.is_none()
            && self.then_schema.is_none()
            && self.else_schema.is_none()
            && self.unevaluated_properties.is_none()
            && self.unevaluated_items.is_none()
            && self.content_encoding.is_none()
            && self.content_media_type.is_none()
            && self.examples.is_none()
            && self.exclusive_minimum.is_none()
            && self.exclusive_maximum.is_none()
    }
}

/// Boxed [`Schema31`] storage on [`Schema`]: `None` costs no allocation and
/// serialises as an empty object under `#[serde(flatten)]`; any present
/// keyword allocates one box. The custom `Deserialize` hands the flattened map
/// to [`Schema31`]'s struct deserializer so serde consumes the recognised
/// typed keys and leaves every other key for [`Schema::extensions`].
#[derive(Debug, Default, Clone)]
pub struct Schema31Field(Option<Box<Schema31>>);

impl Schema31Field {
    /// The boxed typed keywords, or `None` when none is set.
    pub fn as_ref(&self) -> Option<&Schema31> {
        self.0.as_deref()
    }

    /// Mutable access to the boxed typed keywords, when present.
    pub fn as_mut(&mut self) -> Option<&mut Schema31> {
        self.0.as_deref_mut()
    }

    /// Mutable access to the typed keywords, allocating the box on first use.
    pub fn get_or_insert(&mut self) -> &mut Schema31 {
        self.0.get_or_insert_with(|| Box::new(Schema31::default()))
    }

    /// Whether no typed keyword is stored.
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|k31| k31.is_empty())
    }
}

impl<'de> Deserialize<'de> for Schema31Field {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let k31 = Schema31::deserialize(deserializer)?;
        Ok(Schema31Field(if k31.is_empty() {
            None
        } else {
            Some(Box::new(k31))
        }))
    }
}

impl Serialize for Schema31Field {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match &self.0 {
            Some(k31) => k31.serialize(serializer),
            None => serializer.serialize_struct("Schema31", 0)?.end(),
        }
    }
}

impl<'de> Deserialize<'de> for Schema {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct SchemaVisitor;

        impl<'de> serde::de::Visitor<'de> for SchemaVisitor {
            type Value = Schema;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("a JSON Schema (an object, or the boolean `true`/`false`)")
            }

            // JSON Schema 2020-12 §4.3.2: `true` is the empty schema and
            // `false` accepts nothing, and both are legal wherever a schema
            // is (#167), a component root included.
            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Ok(Schema {
                    bool_schema: Some(value),
                    ..Schema::default()
                })
            }

            fn visit_map<A>(self, map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut schema =
                    Schema::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                schema.normalize_null_type();
                Ok(schema)
            }
        }

        deserializer.deserialize_any(SchemaVisitor)
    }
}

impl Serialize for Schema {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if let Some(value) = self.bool_schema {
            // A boolean schema carries no other keyword: it is written as the
            // boolean the document used, never as `{}`.
            debug_assert!(
                self.is_bare_bool(),
                "a boolean schema must not carry other keywords"
            );
            return serializer.serialize_bool(value);
        }
        Schema::serialize(self, serializer)
    }
}

impl Schema {
    /// Whether this schema is nothing but its boolean form.
    fn is_bare_bool(&self) -> bool {
        self.bool_schema.is_some() && self.reference.is_none() && self.has_no_keywords()
    }

    /// Whether this schema is nothing but a `$ref` (no sibling keyword).
    pub(crate) fn is_bare_reference(&self) -> bool {
        self.reference.is_some() && self.has_no_keywords()
    }

    /// Whether every keyword of the object form is unset (the boolean form and
    /// the bare-reference form are checked by the callers).
    fn has_no_keywords(&self) -> bool {
        self.title.is_none()
            && self.description.is_none()
            && self.schema_type.is_none()
            && self.format.is_none()
            && self.properties.is_none()
            && self.items.is_none()
            && self.required.is_none()
            && self.all_of.is_none()
            && self.one_of.is_none()
            && self.any_of.is_none()
            && self.enum_values.is_none()
            && self.nullable.is_none()
            && self.additional_properties.is_none()
            && self.k31.is_empty()
            && self.extensions.is_empty()
    }

    /// The boxed 3.1 typed keywords, or `None` when none is set.
    pub fn k31(&self) -> Option<&Schema31> {
        self.k31.as_ref()
    }

    /// Mutable access to the 3.1 typed keywords, when present.
    pub fn k31_mut(&mut self) -> Option<&mut Schema31> {
        self.k31.as_mut()
    }

    /// Mutable access to the 3.1 typed keywords, allocating on first use.
    pub fn k31_or_insert(&mut self) -> &mut Schema31 {
        self.k31.get_or_insert()
    }

    pub(crate) fn const_value(&self) -> Option<&serde_json::Value> {
        self.k31().and_then(|k31| k31.const_value.as_ref())
    }

    pub(crate) fn prefix_items(&self) -> Option<&Vec<Schema>> {
        self.k31().and_then(|k31| k31.prefix_items.as_ref())
    }

    pub(crate) fn pattern_properties(&self) -> Option<&IndexMap<String, Schema>> {
        self.k31().and_then(|k31| k31.pattern_properties.as_ref())
    }

    pub(crate) fn dependent_required(&self) -> Option<&IndexMap<String, Vec<String>>> {
        self.k31().and_then(|k31| k31.dependent_required.as_ref())
    }

    pub(crate) fn not(&self) -> Option<&Schema> {
        self.k31().and_then(|k31| k31.not.as_deref())
    }

    pub(crate) fn if_schema(&self) -> Option<&Schema> {
        self.k31().and_then(|k31| k31.if_schema.as_deref())
    }

    pub(crate) fn then_schema(&self) -> Option<&Schema> {
        self.k31().and_then(|k31| k31.then_schema.as_deref())
    }

    pub(crate) fn else_schema(&self) -> Option<&Schema> {
        self.k31().and_then(|k31| k31.else_schema.as_deref())
    }

    pub(crate) fn unevaluated_properties(&self) -> Option<&AdditionalProperties> {
        self.k31()
            .and_then(|k31| k31.unevaluated_properties.as_ref())
    }

    pub(crate) fn unevaluated_items(&self) -> Option<&AdditionalProperties> {
        self.k31().and_then(|k31| k31.unevaluated_items.as_ref())
    }

    pub(crate) fn content_encoding(&self) -> Option<&str> {
        self.k31().and_then(|k31| k31.content_encoding.as_deref())
    }

    pub(crate) fn content_media_type(&self) -> Option<&str> {
        self.k31().and_then(|k31| k31.content_media_type.as_deref())
    }

    pub(crate) fn examples(&self) -> Option<&serde_json::Value> {
        self.k31().and_then(|k31| k31.examples.as_ref())
    }

    pub(crate) fn exclusive_minimum(&self) -> Option<&serde_json::Value> {
        self.k31().and_then(|k31| k31.exclusive_minimum.as_ref())
    }

    pub(crate) fn exclusive_maximum(&self) -> Option<&serde_json::Value> {
        self.k31().and_then(|k31| k31.exclusive_maximum.as_ref())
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
    /// Typed OpenAPI 3.1 / JSON Schema 2020-12 keywords (#167), boxed so a
    /// schema without them pays one pointer rather than fifteen inline
    /// `Option`s. See [`Schema31`].
    #[serde(flatten)]
    pub k31: Schema31Field,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
    /// `true` or `false` when this schema *is* a boolean schema (JSON Schema
    /// 2020-12 §4.3.2). Every other field is unset in that case; `Serialize`
    /// writes the boolean, not an object. Never deserialised from an object,
    /// so a `true`/`false` spelling survives parse, render and diff (#167).
    #[serde(skip)]
    pub bool_schema: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The 3.1 keywords are typed fields (#167), so they leave `extensions`
    /// and must round-trip through `spec_json` exactly as written.
    #[test]
    fn typed_keywords_round_trip_as_written() {
        let value = json!({
            "const": "x",
            "prefixItems": [{"type": "string"}, false],
            "patternProperties": {"^x": {"type": "integer"}},
            "dependentRequired": {"a": ["b"]},
            "not": {"type": "null"},
            "if": {"type": "object"},
            "then": {"required": ["a"]},
            "else": true,
            "unevaluatedProperties": false,
            "unevaluatedItems": {"type": "string"},
            "contentEncoding": "base64",
            "contentMediaType": "application/json",
            "examples": [1, {"a": 2}],
            "exclusiveMinimum": 1.5,
            "exclusiveMaximum": 3
        });
        let schema: Schema = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&schema).unwrap(), value);
        // A boolean schema is written as the boolean, not as an empty object.
        let never: Schema = serde_json::from_value(json!(false)).unwrap();
        assert_eq!(never.bool_schema, Some(false));
        assert_eq!(serde_json::to_value(&never).unwrap(), json!(false));
    }

    /// The flattened typed-keyword group serialises in the same order as the
    /// fields did directly, ahead of the sorted extension keys.
    #[test]
    fn typed_keywords_serialize_in_declaration_order() {
        let schema: Schema = serde_json::from_str(
            r#"{"zeta":1,"exclusiveMinimum":1.5,"title":"T","examples":[1],"contentEncoding":"base64","const":"x","prefixItems":[],"patternProperties":{},"alpha":2}"#,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_string(&schema).unwrap(),
            r#"{"title":"T","const":"x","prefixItems":[],"patternProperties":{},"contentEncoding":"base64","examples":[1],"exclusiveMinimum":1.5,"alpha":2,"zeta":1}"#
        );
    }

    /// B-1: `examples` is typed but lenient, so an object (or any JSON shape)
    /// still parses and round-trips as written.
    #[test]
    fn examples_accept_any_shape() {
        for value in [
            serde_json::json!([1, {"a": 2}]),
            serde_json::json!({"Example 1": {"value": {"a": 1}}}),
            serde_json::json!("scalar"),
        ] {
            let schema: Schema =
                serde_json::from_value(serde_json::json!({"examples": value.clone()})).unwrap();
            assert_eq!(schema.examples(), Some(&value));
            assert_eq!(
                serde_json::to_value(&schema).unwrap(),
                serde_json::json!({"examples": value})
            );
        }
    }

    /// JSVAL §6.1.3 allows any value, `null` included, and the docs promise it
    /// survives: `Option`'s own `Deserialize` would read `null` as absent.
    #[test]
    fn const_null_is_present_not_absent() {
        let schema: Schema = serde_json::from_value(json!({"const": null})).unwrap();
        assert_eq!(schema.const_value(), Some(&serde_json::Value::Null));
        assert_eq!(
            serde_json::to_value(&schema).unwrap(),
            json!({"const": null})
        );
        assert!(!schema.is_bare_reference());
        let absent: Schema = serde_json::from_value(json!({})).unwrap();
        assert_eq!(absent.const_value(), None);
        assert!(absent.k31().is_none());
    }
}
