//! The OpenAPI document model: the serde structs that mirror the source spec.

use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::schema::Schema;

/// One entry in the Paths Object. Extensions stay in the serialized OpenAPI
/// value so path-item `$ref`s can target vendor metadata entries, but are not
/// treated as routes during extraction.
#[derive(Debug, Serialize)]
#[serde(untagged)]
enum PathEntry {
    Route(Box<PathItem>),
    Extension(serde_json::Value),
}

/// Paths Object preserving its input order and arbitrary vendor extensions.
#[derive(Debug, Default, Serialize)]
#[serde(transparent)]
pub(crate) struct PathsObject {
    entries: IndexMap<String, PathEntry>,
}

impl PathsObject {
    pub(crate) fn is_empty(&self) -> bool {
        !self
            .entries
            .values()
            .any(|entry| matches!(entry, PathEntry::Route(_)))
    }

    pub(crate) fn routes(&self) -> impl Iterator<Item = (&str, &PathItem)> {
        self.entries.iter().filter_map(|(name, entry)| match entry {
            PathEntry::Route(item) => Some((name.as_str(), item.as_ref())),
            PathEntry::Extension(_) => None,
        })
    }

    /// The routes by value, in declaration order, dropping extension entries.
    pub(crate) fn into_routes(self) -> impl Iterator<Item = (String, PathItem)> {
        self.entries
            .into_iter()
            .filter_map(|(name, entry)| match entry {
                PathEntry::Route(item) => Some((name, *item)),
                PathEntry::Extension(_) => None,
            })
    }
}

impl<'de> Deserialize<'de> for PathsObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct PathsVisitor;

        impl<'de> serde::de::Visitor<'de> for PathsVisitor {
            type Value = PathsObject;

            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an OpenAPI Paths Object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: serde::de::MapAccess<'de>,
            {
                let mut entries = IndexMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    let entry = if key.starts_with("x-") {
                        PathEntry::Extension(map.next_value::<serde_json::Value>()?)
                    } else {
                        PathEntry::Route(Box::new(map.next_value::<PathItem>()?))
                    };
                    entries.insert(key, entry);
                }
                Ok(PathsObject { entries })
            }
        }

        deserializer.deserialize_map(PathsVisitor)
    }
}

/// The Webhooks Object: every key is a webhook name (OAS 3.1.1 §4.8.1).
/// Unlike the Paths Object there is no `x-*` extension rule here, so a
/// webhook may be called `x-newPet` and must still be a webhook.
#[derive(Debug, Default, Serialize)]
#[serde(transparent)]
pub(crate) struct WebhooksObject {
    entries: IndexMap<String, PathItem>,
}

impl WebhooksObject {
    /// Whether the object declares no webhook at all.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every webhook in declaration order, `x-*` names included.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &PathItem)> {
        self.entries
            .iter()
            .map(|(name, item)| (name.as_str(), item))
    }

    /// Every webhook by value, in declaration order.
    pub(crate) fn into_entries(self) -> impl Iterator<Item = (String, PathItem)> {
        self.entries.into_iter()
    }
}

impl<'de> Deserialize<'de> for WebhooksObject {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // No `x-*` branch: §4.8.1 defines `webhooks` as a map of Path Item
        // Objects, with none of the Paths Object's Specification Extensions
        // clause (§4.8.8), so every key is a webhook.
        let entries = IndexMap::<String, PathItem>::deserialize(deserializer)?;
        Ok(WebhooksObject { entries })
    }
}

/// Serializes a flattened `extensions` map with sorted keys. `HashMap`
/// iteration order is random per process and serde_json's `preserve_order`
/// would keep it, so JSON built from these models (neutral contract v2
/// attributes) would otherwise differ byte-for-byte between runs.
pub(super) fn sorted_extensions<S: serde::Serializer>(
    extensions: &HashMap<String, serde_json::Value>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut entries: Vec<_> = extensions.iter().collect();
    entries.sort_by_key(|(key, _)| *key);
    serializer.collect_map(entries)
}

/// OpenAPI spec model with flexibility for both 2.0 and 3.0 formats
#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct OpenApiSpec {
    // Support both "swagger" (2.0) and "openapi" (3.0+) version identifiers
    #[serde(rename = "swagger", alias = "openapi", default)]
    pub spec_version: Option<String>,

    pub info: Info,

    // Tags are optional
    pub tags: Option<Vec<Tag>>,

    // Optional since OAS 3.1 (#167): a document may carry only `components`
    // or `webhooks`. IndexMap preserves spec order for deterministic output.
    #[serde(default)]
    pub paths: PathsObject,

    // The Webhooks Object (OAS 3.1.1 §4.8.1), a map of Path Item Objects
    // keyed by webhook name (#167).
    #[serde(default, skip_serializing_if = "WebhooksObject::is_empty")]
    pub webhooks: WebhooksObject,

    // Optional servers field (OpenAPI 3.0+)
    pub servers: Option<Vec<Server>>,

    // Optional components field (OpenAPI 3.0+)
    pub components: Option<Components>,

    // Optional security field
    pub security: Option<Vec<HashMap<String, Vec<String>>>>,

    // Capture all other fields we don't explicitly model
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Info {
    pub title: String,
    pub version: String,
    pub description: Option<String>,
    /// A short summary of the API (OAS 3.1.1 §4.8.2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Licence metadata (OAS 3.1.1 §4.8.4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<License>,
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

/// The License Object (OAS 3.1.1 §4.8.4): `name` is required, `identifier`
/// and `url` are mutually exclusive (both are read when a document writes
/// both, since nothing requires a reader to reject it).
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct License {
    /// The licence name.
    pub name: Option<String>,
    /// An SPDX licence expression.
    pub identifier: Option<String>,
    /// The licence URL.
    pub url: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Tag {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct PathItem {
    #[serde(rename = "get", skip_serializing_if = "Option::is_none")]
    pub get: Option<Box<Operation>>,
    #[serde(rename = "put", skip_serializing_if = "Option::is_none")]
    pub put: Option<Box<Operation>>,
    #[serde(rename = "post", skip_serializing_if = "Option::is_none")]
    pub post: Option<Box<Operation>>,
    #[serde(rename = "delete", skip_serializing_if = "Option::is_none")]
    pub delete: Option<Box<Operation>>,
    #[serde(rename = "options", skip_serializing_if = "Option::is_none")]
    pub options: Option<Box<Operation>>,
    #[serde(rename = "head", skip_serializing_if = "Option::is_none")]
    pub head: Option<Box<Operation>>,
    #[serde(rename = "patch", skip_serializing_if = "Option::is_none")]
    pub patch: Option<Box<Operation>>,
    #[serde(rename = "trace", skip_serializing_if = "Option::is_none")]
    pub trace: Option<Box<Operation>>,
    #[serde(rename = "parameters", skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Vec<Parameter>>,
    /// A short summary of the path item (OAS 3.1.1 §4.8.9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// A description of the path item (OAS 3.1.1 §4.8.9).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// An alternative `servers` array for every operation in this path item
    /// (OAS 3.1.1 §4.8.9), overriding the root `servers` when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub servers: Option<Vec<Server>>,
    // A path item may itself be a `$ref` into `components/pathItems`; capture it
    // so the parser can resolve it instead of silently dropping the operations.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

impl PathItem {
    /// Adds what the path item this one's `$ref` names declares, and takes over
    /// that item's own `$ref`. What is written here wins; `parameters` are kept
    /// from both, here last, because the parser lets the last of a name win.
    pub(crate) fn merge_target(&mut self, target: PathItem) {
        fn fill<T>(field: &mut Option<T>, target: Option<T>) {
            if field.is_none() {
                *field = target;
            }
        }
        fill(&mut self.get, target.get);
        fill(&mut self.put, target.put);
        fill(&mut self.post, target.post);
        fill(&mut self.delete, target.delete);
        fill(&mut self.options, target.options);
        fill(&mut self.head, target.head);
        fill(&mut self.patch, target.patch);
        fill(&mut self.trace, target.trace);
        fill(&mut self.summary, target.summary);
        fill(&mut self.description, target.description);
        fill(&mut self.servers, target.servers);
        if let Some(mut parameters) = target.parameters {
            parameters.extend(self.parameters.take().unwrap_or_default());
            self.parameters = Some(parameters);
        }
        for (key, value) in target.extensions {
            self.extensions.entry(key).or_insert(value);
        }
        self.reference = target.reference;
    }

    /// The eight HTTP operations paired with their lowercase method name, in a
    /// stable order. Centralizes the method list so callers don't repeat it.
    pub fn operations(&self) -> [(&'static str, Option<&Operation>); 8] {
        [
            ("get", self.get.as_deref()),
            ("post", self.post.as_deref()),
            ("put", self.put.as_deref()),
            ("delete", self.delete.as_deref()),
            ("options", self.options.as_deref()),
            ("head", self.head.as_deref()),
            ("patch", self.patch.as_deref()),
            ("trace", self.trace.as_deref()),
        ]
    }

    /// Takes the eight operations out of the path item, in the same order as
    /// [`Self::operations`].
    pub(crate) fn take_operations(&mut self) -> [(&'static str, Option<Box<Operation>>); 8] {
        [
            ("get", self.get.take()),
            ("post", self.post.take()),
            ("put", self.put.take()),
            ("delete", self.delete.take()),
            ("options", self.options.take()),
            ("head", self.head.take()),
            ("patch", self.patch.take()),
            ("trace", self.trace.take()),
        ]
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Operation {
    pub tags: Option<Vec<String>>,
    pub summary: Option<String>,
    pub description: Option<String>,
    #[serde(rename = "operationId")]
    pub operation_id: Option<String>,
    pub parameters: Option<Vec<Parameter>>,
    #[serde(rename = "requestBody", skip_serializing_if = "Option::is_none")]
    pub request_body: Option<Box<RequestBody>>,
    // Defaulted so an operation missing `responses` doesn't fail the whole parse.
    #[serde(default)]
    pub responses: IndexMap<String, Response>,
    pub deprecated: Option<bool>,
    #[serde(rename = "security", skip_serializing_if = "Option::is_none")]
    pub security: Option<Vec<HashMap<String, Vec<String>>>>,
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

/// A parameter declaration, or a synthetic OAS3 request-body parameter.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Parameter {
    // A parameter may be a `$ref` into `components/parameters`; capture it so the
    // parser can resolve it. `name`/`in` default to empty so the bare `$ref` form
    // (which omits them) still deserializes — they come from the resolved target.
    /// A `$ref` URI into the source specification.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// The declared name.
    #[serde(default)]
    pub name: String,
    /// Optional source description.
    pub description: Option<String>,
    /// A short summary which, on a Reference Object, overrides the target's
    /// (OAS 3.1.1 §4.8.23).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Parameter location (`in`) from the specification.
    #[serde(rename = "in", default)]
    pub parameter_in: String,
    /// Requiredness from the source declaration.
    pub required: Option<bool>,
    /// Declared schema for this value.
    pub schema: Option<Schema>,
    // Example carriers. Real OpenAPI 3 parameters may define these directly; the
    // parser also reuses them to ferry a request body's media-type examples into
    // the synthetic `body` parameter so the generator can render them.
    /// Single source example, including explicit JSON null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub example: Option<serde_json::Value>,
    /// Named source examples in declaration order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub examples: Option<IndexMap<String, Example>>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
    /// The `requestBody.content` key a synthetic OpenAPI 3 body parameter
    /// was made from (one per media type); `None` for every declared
    /// parameter, including a Swagger 2 `in: body` one. Never serialized.
    #[serde(skip)]
    pub media_type: Option<String>,
}

/// A response declaration with its schema and media types.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Response {
    // A response may be given as a `$ref` into `components/responses`;
    // `resolve_response_ref` resolves it during parsing.
    /// A `$ref` URI into the source specification.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Optional source description.
    pub description: Option<String>,
    /// A short summary which, on a Reference Object, overrides the target's
    /// (OAS 3.1.1 §4.8.23).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Declared schema for this value.
    pub schema: Option<Schema>,
    /// Media types in declaration order.
    #[serde(rename = "content", skip_serializing_if = "Option::is_none")]
    pub content: Option<IndexMap<String, MediaType>>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

// Server definition for OpenAPI 3.0+
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Server {
    pub url: String,
    pub description: Option<String>,
    pub variables: Option<HashMap<String, ServerVariable>>,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct ServerVariable {
    #[serde(rename = "enum")]
    pub enum_values: Option<Vec<String>>,
    pub default: String,
    pub description: Option<String>,
}

// Components definition for OpenAPI 3.0+
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Components {
    pub schemas: Option<IndexMap<String, Schema>>,
    pub responses: Option<HashMap<String, Response>>,
    pub parameters: Option<HashMap<String, Parameter>>,
    // IndexMap so example references resolve to a deterministically ordered set.
    pub examples: Option<IndexMap<String, Example>>,
    #[serde(rename = "requestBodies")]
    pub request_bodies: Option<HashMap<String, RequestBody>>,
    pub headers: Option<HashMap<String, Header>>,
    // IndexMap preserves spec order so the Authentication section is deterministic
    #[serde(rename = "securitySchemes")]
    pub security_schemes: Option<IndexMap<String, SecurityScheme>>,
    pub links: Option<HashMap<String, Link>>,
    pub callbacks: Option<HashMap<String, Callback>>,
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

// Example struct
/// A named example declaration or reference.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Example {
    // A media-type `examples` entry may be a `$ref` into `components/examples`;
    // capture it so the generator can resolve the reference.
    /// A `$ref` URI into the source specification.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// Optional operation summary.
    pub summary: Option<String>,
    /// Optional source description.
    pub description: Option<String>,
    /// Inline example value.
    pub value: Option<serde_json::Value>,
    /// URI of an externally stored example.
    #[serde(rename = "externalValue", skip_serializing_if = "Option::is_none")]
    pub external_value: Option<String>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

// RequestBody struct
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct RequestBody {
    // A `requestBody` may itself be a `$ref` into `components/requestBodies`;
    // capture it so the parser can resolve the reference before use. `content`
    // defaults to empty so the `$ref` form (which omits it) still deserializes.
    #[serde(rename = "$ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    pub description: Option<String>,
    /// A short summary which, on a Reference Object, overrides the target's
    /// (OAS 3.1.1 §4.8.23).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default)]
    pub content: IndexMap<String, MediaType>,
    pub required: Option<bool>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

// MediaType struct
/// Schema, examples, and encoding for a media type.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct MediaType {
    /// Declared schema for this value.
    pub schema: Option<Schema>,
    /// Single source example, including explicit JSON null.
    pub example: Option<serde_json::Value>,
    // IndexMap preserves spec order so rendered examples are deterministic.
    /// Named source examples in declaration order.
    pub examples: Option<IndexMap<String, Example>>,
    /// Per-property encoding declarations.
    pub encoding: Option<HashMap<String, Encoding>>,
    /// Unrecognized source fields preserved as JSON values.
    #[serde(flatten, serialize_with = "sorted_extensions")]
    pub extensions: HashMap<String, serde_json::Value>,
}

// Encoding struct
/// Serialization metadata for one media-type property.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Encoding {
    /// Content type for this encoded property.
    #[serde(rename = "contentType")]
    pub content_type: Option<String>,
    /// Header declarations for this encoding.
    pub headers: Option<HashMap<String, Header>>,
    /// Serialization style declared by the spec.
    pub style: Option<String>,
    /// Whether arrays and objects expand into separate parameters.
    pub explode: Option<bool>,
    /// Whether reserved characters may remain unescaped.
    #[serde(rename = "allowReserved")]
    pub allow_reserved: Option<bool>,
}

// Header struct
/// Header description and schema.
#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Header {
    /// Optional source description.
    pub description: Option<String>,
    /// Declared schema for this value.
    pub schema: Option<Schema>,
}

// SecurityScheme struct
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct SecurityScheme {
    #[serde(rename = "type")]
    pub security_type: String,
    pub description: Option<String>,
    pub name: Option<String>,
    #[serde(rename = "in")]
    pub location: Option<String>,
    pub scheme: Option<String>,
    #[serde(rename = "bearerFormat")]
    pub bearer_format: Option<String>,
    pub flows: Option<OAuthFlows>,
    #[serde(rename = "openIdConnectUrl")]
    pub open_id_connect_url: Option<String>,
}

// OAuthFlows struct
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct OAuthFlows {
    pub implicit: Option<OAuthFlow>,
    pub password: Option<OAuthFlow>,
    #[serde(rename = "clientCredentials")]
    pub client_credentials: Option<OAuthFlow>,
    #[serde(rename = "authorizationCode")]
    pub authorization_code: Option<OAuthFlow>,
}

// OAuthFlow struct
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct OAuthFlow {
    #[serde(rename = "authorizationUrl")]
    pub authorization_url: Option<String>,
    #[serde(rename = "tokenUrl")]
    pub token_url: Option<String>,
    #[serde(rename = "refreshUrl")]
    pub refresh_url: Option<String>,
    pub scopes: HashMap<String, String>,
}

// Link struct
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Link {
    #[serde(rename = "operationRef")]
    pub operation_ref: Option<String>,
    #[serde(rename = "operationId")]
    pub operation_id: Option<String>,
    pub parameters: Option<HashMap<String, serde_json::Value>>,
    #[serde(rename = "requestBody")]
    pub request_body: Option<serde_json::Value>,
    pub description: Option<String>,
    pub server: Option<Server>,
}

// Callback struct - simplistic version
#[derive(Debug, Deserialize, Serialize, Clone)]
pub(crate) struct Callback {
    // A more complete version would define this properly
    #[serde(flatten)]
    pub expression: HashMap<String, serde_json::Value>,
}
