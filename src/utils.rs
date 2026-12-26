use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::Value;

use crate::models::{
    ApiDocumentation, OpenApiSpec, Parameter, PathItem, RequestBody, Response, Schema,
    SecurityDefinition, TYPE_UNION_SEPARATOR,
};

/// Decodes the escape sequences in a JSON Pointer reference token: `~1` → `/`
/// and `~0` → `~` (RFC 6901). The order matters — `~1` must be decoded before
/// `~0` so that an encoded `~1` is not corrupted.
///
/// Borrows `token` when it holds no `~`, the usual case: `diff` decodes every
/// segment of every reported pointer several times (#196).
pub(crate) fn decode_json_pointer_token(token: &str) -> std::borrow::Cow<'_, str> {
    if token.contains('~') {
        std::borrow::Cow::Owned(token.replace("~1", "/").replace("~0", "~"))
    } else {
        std::borrow::Cow::Borrowed(token)
    }
}

/// Resolves a JSON reference within a pre-serialized OpenAPI specification.
///
/// `spec_json` is the spec serialized to a [`serde_json::Value`] once by the
/// caller (see `parse_openapi`); resolution
/// only navigates it, so it never re-serializes the spec per `$ref`.
pub(crate) fn resolve_ref(
    spec_json: &serde_json::Value,
    reference: &str,
) -> Option<serde_json::Value> {
    lookup_ref(spec_json, reference).cloned()
}

/// [`resolve_ref`] without copying the target.
fn lookup_ref<'a>(
    spec_json: &'a serde_json::Value,
    reference: &str,
) -> Option<&'a serde_json::Value> {
    // We only support internal references for now
    let path = reference.strip_prefix("#/")?;

    // Navigate the path
    let mut current = spec_json;
    for component in path.split('/') {
        // Handle escaped JSON pointer components
        let unescaped = decode_json_pointer_token(component);

        current = match current {
            // Component not found -> None
            serde_json::Value::Object(obj) => obj.get(&*unescaped)?,
            // Invalid or out-of-bounds index -> None
            serde_json::Value::Array(arr) => arr.get(unescaped.parse::<usize>().ok()?)?,
            // Cannot navigate further
            _ => return None,
        };
    }

    Some(current)
}

/// The parameter, request body, response or path item `reference` names. It is
/// a URI fragment, so characters such as `{` or a space are percent-encoded in
/// it; a name that literally contains the encoded form wins.
pub(crate) fn lookup_component<'a>(
    spec_json: &'a serde_json::Value,
    reference: &str,
) -> Option<&'a serde_json::Value> {
    lookup_ref(spec_json, reference).or_else(|| lookup_ref(spec_json, &percent_decoded(reference)?))
}

/// `text` with its `%XX` escapes decoded, `None` when it has none or they do
/// not decode to UTF-8.
pub(crate) fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let hex = |at: usize| {
        bytes
            .get(at)
            .and_then(|byte| char::from(*byte).to_digit(16))
    };
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2))
        {
            decoded.push((high * 16 + low) as u8);
            at += 3;
        } else {
            decoded.push(bytes[at]);
            at += 1;
        }
    }
    if decoded.len() == bytes.len() {
        return None;
    }
    String::from_utf8(decoded).ok()
}

/// A resolved parameter, request body or response, with the `summary` and
/// `description` written beside the references that led to it.
struct Resolved<T> {
    target: T,
    summary: Option<String>,
    description: Option<String>,
}

/// Resolves a Reference Object. The component may itself be one
/// (`components.requestBodies.A: {$ref: .../B}`), so the chain is followed to
/// the component it ends at; of the texts on the way, the one nearest the use
/// is kept. A chain that dangles, loops or ends at something that is not a `T`
/// gives its first target, as written.
fn resolve_component<'a, T: serde::Deserialize<'a>>(
    spec_json: &'a serde_json::Value,
    reference: &str,
) -> Option<Resolved<T>> {
    let first = lookup_component(spec_json, reference)?;
    let end = follow_references(spec_json, reference, first);
    end.and_then(|(target, summary, description)| {
        Some(Resolved {
            target: T::deserialize(target).ok()?,
            summary,
            description,
        })
    })
    .or_else(|| {
        Some(Resolved {
            target: T::deserialize(first).ok()?,
            summary: None,
            description: None,
        })
    })
}

/// Whether the component `target`, reached through `reference`, only stands for
/// `next`. One that declares fields of its own beside a `$ref` to something
/// other than its like is a component with a misplaced `$ref` (a parameter's
/// schema belongs under `schema`), and those fields are what it says.
fn continues_chain(reference: &str, target: &serde_json::Value, next: &str) -> bool {
    let decode = |text: &str| percent_decoded(text).unwrap_or_else(|| text.to_owned());
    let (reference, next) = (decode(reference), decode(next));
    let is_schema = ["#/components/schemas/", "#/definitions/"]
        .iter()
        .any(|schemas| next.starts_with(schemas));
    if is_schema {
        return false;
    }
    let section = |text: &str| text.rsplit_once('/').map(|(section, _)| section.to_owned());
    if section(&reference) == section(&next) {
        return true;
    }
    target.as_object().is_some_and(|fields| {
        fields.keys().all(|key| {
            matches!(key.as_str(), "$ref" | "summary" | "description") || key.starts_with("x-")
        })
    })
}

type ChainEnd<'a> = (&'a serde_json::Value, Option<String>, Option<String>);

fn follow_references<'a>(
    spec_json: &'a serde_json::Value,
    reference: &str,
    mut target: &'a serde_json::Value,
) -> Option<ChainEnd<'a>> {
    let text = |target: &serde_json::Value, key: &str| {
        target
            .get(key)
            .and_then(|text| text.as_str())
            .map(str::to_owned)
    };
    let (mut summary, mut description) = (None, None);
    let mut seen = std::collections::HashSet::new();
    let mut current = reference;
    while let Some(next) = target.get("$ref").and_then(serde_json::Value::as_str) {
        if !continues_chain(current, target, next) {
            break;
        }
        if next == reference || !seen.insert(next) {
            return None;
        }
        summary = summary.or_else(|| text(target, "summary"));
        description = description.or_else(|| text(target, "description"));
        target = lookup_component(spec_json, next)?;
        current = next;
    }
    Some((target, summary, description))
}

/// Resolves a parameter that may be a `$ref` into `components/parameters`,
/// returning the parameter unchanged when it carries no reference. Returns
/// `None` when a `$ref` is present but cannot be resolved.
///
/// A Reference Object's `summary`/`description` override the target's (OAS
/// 3.1.1 §4.8.23), so they are merged over the resolved parameter; every other
/// sibling is ignored ("SHALL be ignored").
pub(crate) fn resolve_parameter_ref(
    spec_json: &serde_json::Value,
    parameter: &Parameter,
) -> Option<Parameter> {
    let Some(reference) = &parameter.reference else {
        return Some(parameter.clone());
    };
    let resolved = resolve_component::<Parameter>(spec_json, reference)?;
    let mut target = resolved.target;
    let summary = parameter.summary.clone().or(resolved.summary);
    let description = parameter.description.clone().or(resolved.description);
    target.summary = summary.or(target.summary);
    target.description = description.or(target.description);
    Some(target)
}

/// Resolves a response that may be a `$ref` into `components/responses`,
/// returning the response unchanged when it carries no reference. Returns
/// `None` when a `$ref` is present but cannot be resolved. `summary` and
/// `description` siblings override the target's (OAS 3.1.1 §4.8.23).
pub(crate) fn resolve_response_ref(
    spec_json: &serde_json::Value,
    response: &Response,
) -> Option<Response> {
    let Some(reference) = &response.reference else {
        return Some(response.clone());
    };
    let resolved = resolve_component::<Response>(spec_json, reference)?;
    let mut target = resolved.target;
    let summary = response.summary.clone().or(resolved.summary);
    let description = response.description.clone().or(resolved.description);
    target.summary = summary.or(target.summary);
    target.description = description.or(target.description);
    Some(target)
}

/// Resolves a request body that may itself be a `$ref` into
/// `components/requestBodies`, returning the concrete request body. A bare
/// `requestBody: { "$ref": ... }` carries no `content`, so without this the
/// synthetic body parameter would be dropped (or the spec would fail to parse).
/// `summary` and `description` siblings override the target's.
pub(crate) fn resolve_request_body_ref(
    spec_json: &serde_json::Value,
    request_body: &RequestBody,
) -> Option<RequestBody> {
    let Some(reference) = &request_body.reference else {
        return Some(request_body.clone());
    };
    let resolved = resolve_component::<RequestBody>(spec_json, reference)?;
    let mut target = resolved.target;
    let summary = request_body.summary.clone().or(resolved.summary);
    let description = request_body.description.clone().or(resolved.description);
    target.summary = summary.or(target.summary);
    target.description = description.or(target.description);
    Some(target)
}

/// Resolves a path item that may be a `$ref` into `components/pathItems`.
///
/// A path item is not a Reference Object: its `$ref` is a field like any
/// other, and OpenAPI leaves only a field declared on both sides undefined. So
/// the operations, parameters and texts beside each `$ref` are kept, and of two
/// that collide the one nearest the use wins ([`PathItem::merge_target`]).
///
/// Returns `None` only when a `$ref` cannot be resolved and nothing is written
/// beside it, so the caller can warn and skip rather than silently emitting an
/// empty path item. A `reference` left in the result did not resolve.
pub(crate) fn resolve_path_item_ref(
    spec_json: &serde_json::Value,
    path_item: &PathItem,
) -> Option<PathItem> {
    let mut item = path_item.clone();
    let mut seen = std::collections::HashSet::new();
    while let Some(reference) = item.reference.take() {
        let target = seen
            .insert(reference.clone())
            .then(|| lookup_component(spec_json, &reference))
            .flatten()
            .and_then(|target| <PathItem as serde::Deserialize>::deserialize(target).ok());
        match target {
            Some(target) => item.merge_target(target),
            None => {
                let resolved_any = seen.len() > 1;
                let declares_any = item.operations().iter().any(|(_, op)| op.is_some());
                item.reference = Some(reference);
                return (resolved_any || declares_any).then_some(item);
            }
        }
    }
    Some(item)
}

/// Looks up a schema by `$ref`: a declared component (the OpenAPI 3 form
/// `#/components/schemas/Name` and the Swagger 2 form `#/definitions/Name`,
/// both of which the parser collects into [`ApiDocumentation::schemas`]), or a
/// local JSON Pointer the document references (`#/$defs/Name`, #167), keyed by
/// its decoded text. Returns `None` for any other reference shape, and for a
/// pointer whose target is not a schema (it is not retained).
pub(crate) fn resolve_schema_reference<'a>(
    reference: &str,
    doc: &'a ApiDocumentation,
) -> Option<&'a Schema> {
    let name = crate::resolve::reference_name(reference)?;
    doc.schemas
        .get(&name)
        .or_else(|| doc.pointer_targets.get(&name))
}

/// Whether `schema` is a `$ref` carrying a non-annotation sibling keyword that
/// changes the effective schema (#167). A bare or annotation-only `$ref` keeps
/// its one-row link; one with overlay siblings renders the effective merged
/// schema in both linked and inline modes (Q-1).
pub(crate) fn schema_has_overlay_siblings(schema: &Schema) -> bool {
    // Read off the model rather than its serialized keys: every typed keyword
    // but `title`/`description` is structural, and the remaining keys sit in
    // `extensions`. Rendering asks this once per `$ref` row.
    if schema.reference.is_none() || schema.bool_schema.is_some() {
        return false;
    }
    schema.has_structural_keywords()
        || schema
            .extensions
            .keys()
            .any(|key| !key.starts_with("x-") && !ANNOTATION_KEYS.contains(&key.as_str()))
}

/// The effective schema a `$ref` names, with the referencing schema's sibling
/// keywords laid over the target (siblings win), exactly as resolution merges
/// them (D-R6). This is the documented #181 overlay contract, not a JSON Schema
/// conjunction: sibling top-level keys replace the target's, un-overlaid keys
/// are inherited. Both linked and `--inline-schemas` rendering read this and
/// agree. `None` when the reference does not resolve; a bare `$ref` returns the
/// target itself. A `true` target leaves the sibling alone (with no `$ref`),
/// and a `false` target stays `false` (the conjunction with false accepts
/// nothing).
pub(crate) fn resolve_schema_reference_merged<'a>(
    reference: &str,
    sibling: &Schema,
    doc: &'a ApiDocumentation,
) -> Option<std::borrow::Cow<'a, Schema>> {
    use std::borrow::Cow;

    let target = resolve_schema_reference(reference, doc)?;
    if sibling.is_bare_reference() {
        return Some(Cow::Borrowed(target));
    }
    match target.bool_schema {
        Some(true) => {
            let mut overlaid = sibling.clone();
            overlaid.reference = None;
            overlaid.bool_schema = None;
            Some(Cow::Owned(overlaid))
        }
        // Conjunction with `false` accepts nothing; never carry the sibling's
        // `$ref` into the inline loop (B-4).
        Some(false) => Some(Cow::Owned(Schema {
            bool_schema: Some(false),
            ..Schema::default()
        })),
        None => {
            let mut merged = target.clone();
            merged.overlay(sibling);
            Some(Cow::Owned(merged))
        }
    }
}

/// Keys that document a schema without changing the shape it accepts. They are
/// dropped before comparison so a reworded description is not a "change".
/// `deprecated` is tracked at the endpoint level instead. Schema-level
/// `examples` is semantic (#167) and is not in this list. `$schema` is
/// deliberately ignored: Vimanam does not switch vocabularies, so a changed
/// dialect declaration is not reported (Q-2, B-10).
pub(crate) const ANNOTATION_KEYS: [&str; 5] =
    ["description", "title", "example", "deprecated", "$schema"];

/// Keywords whose value is a map of *names* to schemas. The names are data, so
/// annotation stripping must not touch them (a property may be called
/// `description`); only the schemas underneath are canonicalised.
const SCHEMA_MAP_KEYS: [&str; 5] = [
    "properties",
    "patternProperties",
    "definitions",
    "$defs",
    "dependentSchemas",
];

/// Keywords whose value is a single nested schema.
const SCHEMA_KEYS: [&str; 11] = [
    "items",
    "additionalProperties",
    "not",
    "unevaluatedProperties",
    "unevaluatedItems",
    "if",
    "then",
    "else",
    "contains",
    "propertyNames",
    "contentSchema",
];

/// Keywords whose value is a list of schemas.
const SCHEMA_LIST_KEYS: [&str; 4] = ["allOf", "oneOf", "anyOf", "prefixItems"];

/// Keywords whose value is an order-insensitive set.
const SET_KEYS: [&str; 2] = ["required", "enum"];

/// The role canonicalisation gives the value of `key` in a schema, for the
/// grammar-agreement test (`value::schema_grammar_consumers_agree`).
#[cfg(all(test, feature = "openapi"))]
pub(crate) fn schema_key_role(key: &str) -> &'static str {
    if SCHEMA_MAP_KEYS.contains(&key) {
        "map"
    } else if SCHEMA_LIST_KEYS.contains(&key) {
        "list"
    } else if SCHEMA_KEYS.contains(&key) {
        "schema"
    } else if SET_KEYS.contains(&key) {
        "set"
    } else {
        "opaque"
    }
}

/// Rewrites a (resolved) schema value into a canonical form so that two
/// semantically equal schemas compare equal and, when they differ, the
/// differences are reported in a stable order:
///
/// - `required` and `enum` arrays are sorted (their order carries no meaning),
///   and so are the members of a multi-type `type` ([`canonicalize_type_union`]);
/// - `description`, `title`, `example`, `deprecated`, `$schema` and every `x-*`
///   extension are removed from schema objects (never from the property name
///   maps under `properties`, where such a key is a field name); schema
///   `examples` is semantic and kept (#167);
/// - object keys are sorted, so the walk order never depends on how the model
///   serialised its unmodelled fields.
pub(crate) fn canonicalize_schema_value(value: &mut Value) {
    canonicalize_schema(value);
}

/// Sorts and deduplicates the members of a multi-type `type` value, either the
/// model's `"string | integer"` form or a raw JSON Schema array: JSON Schema
/// `type` arrays are sets, so reordering one is not a change (#166). Single
/// types are left alone.
pub(crate) fn canonicalize_type_union(value: &mut Value) {
    match value {
        Value::String(union) if union.contains(TYPE_UNION_SEPARATOR) => {
            let mut members: Vec<&str> = union.split(TYPE_UNION_SEPARATOR).collect();
            members.sort_unstable();
            members.dedup();
            *union = members.join(TYPE_UNION_SEPARATOR);
        }
        Value::Array(members) => {
            members.sort_by_cached_key(|member| member.to_string());
            members.dedup();
        }
        _ => {}
    }
}

fn canonicalize_schema(value: &mut Value) {
    let Value::Object(map) = value else {
        return;
    };

    map.retain(|key, _| !(key.starts_with("x-") || ANNOTATION_KEYS.contains(&key.as_str())));

    for (key, child) in map.iter_mut() {
        canonicalize_keyword(key, child);
    }

    map.sort_keys();
}

/// What canonicalising a schema object does to the value of its keyword `key`
/// ([`canonicalize_schema_value`]).
pub(crate) fn canonicalize_keyword(key: &str, value: &mut Value) {
    match KeywordForm::of(key) {
        KeywordForm::SchemaMap => {
            if let Value::Object(named) = value {
                for (_, nested) in named.iter_mut() {
                    canonicalize_schema(nested);
                }
                named.sort_keys();
            }
        }
        KeywordForm::Schema => canonicalize_schema(value),
        KeywordForm::SchemaList => {
            if let Value::Array(items) = value {
                for item in items.iter_mut() {
                    canonicalize_schema(item);
                }
            }
        }
        KeywordForm::Type => canonicalize_type_union(value),
        KeywordForm::Set => {
            if let Value::Array(items) = value {
                items.sort_by_cached_key(|item| item.to_string());
            }
        }
        KeywordForm::Data => {}
    }
}

/// How canonicalisation reads the value of a schema keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeywordForm {
    /// Named schemas (`properties`, `$defs`, ...).
    SchemaMap,
    /// One schema (`items`, `if`, ...).
    Schema,
    /// A list of schemas (`allOf`, ...).
    SchemaList,
    Type,
    /// `required` or `enum`.
    Set,
    /// Anything else: kept as written.
    Data,
}

impl KeywordForm {
    pub(crate) fn of(key: &str) -> Self {
        if SCHEMA_MAP_KEYS.contains(&key) {
            KeywordForm::SchemaMap
        } else if SCHEMA_KEYS.contains(&key) {
            KeywordForm::Schema
        } else if SCHEMA_LIST_KEYS.contains(&key) {
            KeywordForm::SchemaList
        } else if key == "type" {
            KeywordForm::Type
        } else if SET_KEYS.contains(&key) {
            KeywordForm::Set
        } else {
            KeywordForm::Data
        }
    }

    /// Whether canonicalising a schema reaches the schemas in the value of its
    /// keyword `key`. Not in a malformed definition, which writes a list where a
    /// map of schemas belongs or the reverse (`canonReaches` in
    /// RefDiffSchema.lean).
    pub(crate) fn reaches_into(key: &str, value: &Value) -> bool {
        matches!(
            (Self::of(key), value),
            (KeywordForm::SchemaMap, Value::Object(_)) | (KeywordForm::SchemaList, Value::Array(_))
        )
    }
}

/// Extracts servers from the OpenAPI spec
pub(crate) fn extract_servers(spec: &OpenApiSpec) -> Vec<String> {
    let mut servers = Vec::new();

    // Check for servers array (OpenAPI 3.0+)
    if let Some(server_list) = &spec.servers {
        for server in server_list {
            servers.push(server.url.clone());
        }
    }
    // Check for host + basePath (OpenAPI 2.0)
    else if let Some(host) = spec.extensions.get("host")
        && let Some(host_str) = host.as_str()
    {
        let mut base_url = if host_str.starts_with("http") {
            host_str.to_string()
        } else {
            // Swagger 2.0 lists its transfer protocols in `schemes`; use the
            // first entry and assume https only when the spec doesn't say.
            let scheme = spec
                .extensions
                .get("schemes")
                .and_then(|schemes| schemes.as_array())
                .and_then(|schemes| schemes.first())
                .and_then(|scheme| scheme.as_str())
                .unwrap_or("https");
            format!("{}://{}", scheme, host_str)
        };

        // Add basePath if present
        if let Some(base_path) = spec.extensions.get("basePath")
            && let Some(path_str) = base_path.as_str()
        {
            if !base_url.ends_with('/') && !path_str.starts_with('/') {
                base_url.push('/');
            }
            base_url.push_str(path_str);
        }

        servers.push(base_url);
    }

    servers
}

/// The text of a scalar. YAML reads an unquoted `name: 1` as a number, which
/// still means the text that is written.
pub(crate) fn scalar_text(value: &serde_json::Value) -> Option<Cow<'_, str>> {
    match value {
        serde_json::Value::String(text) => Some(Cow::Borrowed(text)),
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) => {
            Some(Cow::Owned(value.to_string()))
        }
        _ => None,
    }
}

/// `text`, cut after `max_chars` characters.
pub(crate) fn cut(text: &str, max_chars: usize) -> Cow<'_, str> {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => Cow::Owned(format!("{}…", &text[..end])),
        None => Cow::Borrowed(text),
    }
}

/// Longest text that a `$ref` shows of the scheme it names, in characters: any
/// number of them can name one scheme, whose own line has all of it.
const MAX_REFERENCED_TEXT: usize = 200;

/// The document's security schemes, `components.securitySchemes` and then
/// Swagger 2's `securityDefinitions`: their definitions, and their lines in
/// the `## Authentication` section.
///
/// A local `$ref` to another scheme shares its definition, and its description
/// unless the reference has one (OAS 3.1.1 §4.8.23). What else stands beside the
/// `$ref` is kept apart. A `$ref` that names no declared scheme, or leads back
/// to itself, stays as written.
///
/// Both maps keep the order of the document, so that output is deterministic.
#[allow(clippy::type_complexity)]
pub(crate) fn extract_security_schemes(
    spec: &OpenApiSpec,
) -> (
    IndexMap<String, SecurityDefinition>,
    IndexMap<String, String>,
) {
    let components = spec
        .components
        .as_ref()
        .and_then(|components| components.security_schemes.as_ref());
    let definitions = spec
        .extensions
        .get("securityDefinitions")
        .and_then(|definitions| definitions.as_object());
    let entry = |reference: &str| {
        if let Some(name) = reference.strip_prefix("#/components/securitySchemes/") {
            components?.get_key_value(&*decode_json_pointer_token(name))
        } else if let Some(name) = reference.strip_prefix("#/securityDefinitions/") {
            definitions?.get_key_value(&*decode_json_pointer_token(name))
        } else {
            None
        }
    };
    let lookup = |reference: &str| entry(reference).or_else(|| entry(&percent_decoded(reference)?));

    /// What an entry leads to: the definition, `None` when there is none, and
    /// the nearest description on the way.
    type Target<'a> = (
        Option<Arc<serde_json::Value>>,
        Option<&'a serde_json::Value>,
    );
    // By the address of the entry, so that a chain is walked once.
    let mut targets: HashMap<*const serde_json::Value, Target<'_>> = HashMap::new();
    let mut schemes = IndexMap::new();
    let mut lines = IndexMap::new();
    let written = components.into_iter().flatten().chain(
        definitions
            .into_iter()
            .flatten()
            .filter(|(_, definition)| definition.is_object()),
    );
    for (name, written) in written {
        let mut path = Vec::new();
        let mut at = written;
        let (target, mut description) = loop {
            if let Some(target) = targets.get(&std::ptr::from_ref(at)) {
                break target.clone();
            }
            // What a circle comes back to.
            targets.insert(at, (None, None));
            path.push(at);
            match at.get("$ref").and_then(|reference| reference.as_str()) {
                None => break (Some(Arc::new(at.clone())), None),
                Some(reference) => match lookup(reference) {
                    Some((_, next)) => at = next,
                    None => break (None, None),
                },
            }
        };
        for step in path.into_iter().rev() {
            description = step.get("description").or(description);
            targets.insert(step, (target.clone(), description));
        }
        let (target, description) = targets[&std::ptr::from_ref(written)].clone();
        let named = target
            .is_some()
            .then(|| written.get("$ref")?.as_str().and_then(lookup))
            .flatten();
        let reference = named.map(|(name, _)| {
            let mut beside = written.as_object().cloned().unwrap_or_default();
            beside.shift_remove("$ref");
            (name.clone(), beside)
        });
        let definition = target.unwrap_or_else(|| Arc::new(written.clone()));
        let text = |key: &str, value: Option<&serde_json::Value>, default: &str| {
            let text = value.and_then(scalar_text).unwrap_or(default.into());
            if written.get(key).is_some() {
                text.into_owned()
            } else {
                cut(&text, MAX_REFERENCED_TEXT).into_owned()
            }
        };
        let description = text("description", description, "");
        let kind = text("type", definition.get("type"), "unknown");
        lines.insert(name.clone(), format!("{description} ({kind})"));
        schemes.insert(
            name.clone(),
            SecurityDefinition {
                definition,
                reference,
            },
        );
    }
    (schemes, lines)
}

/// Cleans a string for use as an ID or anchor in Markdown.
///
/// Lowercases, maps every run of non-`[alphanumeric-_]` characters to a single
/// dash, and trims leading/trailing dashes. A single `.replace("--", "-")` only
/// collapses pairs, so runs of 3+ dashes (e.g. from `"a///b"`) would survive;
/// folding character-by-character collapses any-length runs in one pass.
pub(crate) fn clean_for_id(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut last_was_dash = false;

    for c in input.to_lowercase().chars() {
        if c.is_alphanumeric() || c == '_' {
            result.push(c);
            last_was_dash = false;
        } else if !last_was_dash {
            // Any disallowed character (including a literal '-') folds into a
            // single separating dash, collapsing consecutive runs.
            result.push('-');
            last_was_dash = true;
        }
    }

    result.trim_matches('-').to_string()
}

/// Extracts the primary content type from responses
pub(crate) fn extract_content_type(response: &Response) -> Option<String> {
    if let Some(content) = &response.content
        && !content.is_empty()
    {
        return content.keys().next().map(|s| s.to_string());
    }

    // For OpenAPI 2.0, infer from schema
    if response.schema.is_some() {
        return Some("application/json".to_string());
    }

    None
}

/// Shared YAML 1.2 deserialization options for OpenAPI specs and Git candidate
/// sniffing. Enables strict YAML 1.2 booleans (solving the YAML 1.1 "Norway
/// problem" so unquoted `NO`/`yes`/`on`/`off` remain strings), keeps leading-zero
/// and underscored scalars as strings in untyped values to match JSON/OpenAPI
/// semantics, and keeps anti-DoS budgets sized for large multi-MB OpenAPI specs.
/// `enforce_alias_anchor_ratio` is disabled because real OpenAPI specs routinely
/// reuse a handful of shared response/parameter anchors across 100+ endpoints;
/// `AliasLimits::default()` plus `max_aliases`, `max_merge_keys`,
/// `max_recorded_anchor_events`, `max_events`, `max_nodes`, and `max_depth`
/// remain active to guard against alias bombs.
#[cfg(all(feature = "yaml", any(feature = "openapi", feature = "gitrefs")))]
pub(crate) fn yaml_options() -> serde_saphyr::Options {
    serde_saphyr::options! {
        strict_booleans: true,
        leading_zero_numbers_as_strings: true,
        allow_numeric_underscores: false,
        budget: serde_saphyr::budget! {
            max_events: 5_000_000,
            max_nodes: 2_500_000,
            max_depth: 128,
            enforce_alias_anchor_ratio: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{canonicalize_schema_value, clean_for_id};
    use crate::models::{ApiDocumentation, Schema};
    use indexmap::IndexMap;
    use serde_json::{Value, json};

    /// One-off resolution of `schema` against `doc` (see
    /// [`crate::resolve::DocResolver::resolve`] for the rules).
    fn resolve_schema_value(schema: &Schema, doc: &ApiDocumentation) -> Value {
        crate::resolve::DocResolver::new(&doc.schemas).resolve(schema)
    }

    /// A documentation shell holding only the given component schemas.
    fn doc_with_schemas(schemas: &[(&str, Value)]) -> ApiDocumentation {
        ApiDocumentation {
            title: "Test".into(),
            version: "1".into(),
            description: None,
            summary: None,
            license: None,
            json_schema_dialect: None,
            services: Vec::new(),
            endpoints: Vec::new(),
            servers: Vec::new(),
            security_schemes: IndexMap::new(),
            security_definitions: IndexMap::new(),
            security: None,
            schemas: schemas
                .iter()
                .map(|(name, value)| {
                    (
                        (*name).to_string(),
                        serde_json::from_value::<Schema>(value.clone()).unwrap(),
                    )
                })
                .collect(),
            unparsed_schemas: IndexMap::new(),
            pointer_targets: IndexMap::new(),
            examples: IndexMap::new(),
            declared_services: indexmap::IndexSet::new(),
            source: Default::default(),
        }
    }

    fn schema(value: Value) -> Schema {
        serde_json::from_value(value).unwrap()
    }

    fn canonical(value: Value) -> Value {
        let mut value = value;
        canonicalize_schema_value(&mut value);
        value
    }

    // #166: a 3.1 `"null"` type member becomes `nullable`, matching the 3.0
    // spelling, and union members compare as a set.
    #[test]
    fn type_array_null_member_becomes_nullable() {
        let value = |v: Value| serde_json::to_value(schema(v)).unwrap();
        assert_eq!(
            value(json!({"type": ["string", "null"]})),
            json!({"type": "string", "nullable": true})
        );
        assert_eq!(
            value(json!({"type": ["string", "null"]})),
            value(json!({"type": "string", "nullable": true}))
        );
        assert_eq!(value(json!({"type": ["null"]})), json!({"type": "null"}));
        assert_eq!(
            value(json!({"type": ["integer", "null", "integer"]})),
            json!({"type": "integer", "nullable": true})
        );
        assert_eq!(value(json!({"type": "null"})), json!({"type": "null"}));
        assert_eq!(
            value(json!({"type": ["string", "integer"]})),
            json!({"type": "string | integer"})
        );
    }

    #[test]
    fn canonicalize_sorts_type_union_members() {
        assert_eq!(
            canonical(json!({"type": "string | integer"})),
            canonical(json!({"type": "integer | string"}))
        );
        assert_eq!(
            canonical(json!({"type": ["string", "integer", "string"]})),
            json!({"type": ["integer", "string"]})
        );
        // A property named `type` is a field name, not a type keyword.
        assert_eq!(
            canonical(json!({"properties": {"type": {"type": "string"}}})),
            json!({"properties": {"type": {"type": "string"}}})
        );
    }

    #[test]
    fn resolve_schema_value_inlines_nested_component_refs() {
        // Mirrors `Pet.allOf[0]` in schema_refs_oas3.json: the ref inside allOf
        // must be expanded, and so must refs inside the expansion.
        let doc = doc_with_schemas(&[
            (
                "Category",
                json!({"type": "object", "properties": {"id": {"type": "string"}}}),
            ),
            (
                "CreatePetRequest",
                json!({
                    "type": "object",
                    "properties": {
                        "name": {"type": "string"},
                        "category": {"$ref": "#/components/schemas/Category"}
                    }
                }),
            ),
        ]);
        let pet = schema(json!({
            "allOf": [
                {"$ref": "#/components/schemas/CreatePetRequest"},
                {"type": "object", "properties": {"id": {"type": "string"}}}
            ]
        }));

        let resolved = resolve_schema_value(&pet, &doc);

        assert_eq!(
            resolved.pointer("/allOf/0/properties/category/properties/id/type"),
            Some(&json!("string"))
        );
        assert!(!resolved.to_string().contains("$ref"));
    }

    #[test]
    fn resolve_schema_value_terminates_on_self_reference() {
        let doc = doc_with_schemas(&[(
            "Node",
            json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "next": {"$ref": "#/components/schemas/Node"}
                }
            }),
        )]);
        let root = schema(json!({"$ref": "#/components/schemas/Node"}));

        let resolved = resolve_schema_value(&root, &doc);

        // One level is expanded; the re-entry is left as the literal pointer.
        assert_eq!(
            resolved.pointer("/properties/id/type"),
            Some(&json!("string"))
        );
        assert_eq!(
            resolved.pointer("/properties/next"),
            Some(&json!({"$ref": "#/components/schemas/Node"}))
        );
    }

    #[test]
    fn resolve_schema_value_keeps_unresolvable_ref_literal() {
        let doc = doc_with_schemas(&[]);
        let root = schema(json!({
            "type": "object",
            "properties": {"owner": {"$ref": "#/components/schemas/Missing"}}
        }));

        let resolved = resolve_schema_value(&root, &doc);

        assert_eq!(
            resolved.pointer("/properties/owner"),
            Some(&json!({"$ref": "#/components/schemas/Missing"}))
        );
    }

    #[test]
    fn resolve_schema_value_merges_ref_siblings_over_target() {
        let doc = doc_with_schemas(&[("Id", json!({"type": "string", "format": "uuid"}))]);
        let root = schema(json!({"$ref": "#/components/schemas/Id", "format": "ulid"}));

        let resolved = resolve_schema_value(&root, &doc);

        assert_eq!(resolved, json!({"type": "string", "format": "ulid"}));
    }

    #[test]
    fn resolve_schema_value_supports_swagger_definitions() {
        let doc = doc_with_schemas(&[("Pet", json!({"type": "object"}))]);
        let root = schema(json!({"$ref": "#/definitions/Pet"}));

        assert_eq!(resolve_schema_value(&root, &doc), json!({"type": "object"}));
    }

    /// A component chain `L0 -> L1 -> ... -> L<hops>` where every link is an
    /// object whose `next` property references the following link and the last
    /// link is a scalar of type `leaf_type`.
    fn chain_doc(hops: usize, leaf_type: &str) -> ApiDocumentation {
        let mut schemas: Vec<(String, Value)> = (0..hops)
            .map(|index| {
                (
                    format!("L{index}"),
                    json!({
                        "type": "object",
                        "properties": {
                            "next": {"$ref": format!("#/components/schemas/L{}", index + 1)}
                        }
                    }),
                )
            })
            .collect();
        schemas.push((format!("L{hops}"), json!({"type": leaf_type})));
        let borrowed: Vec<(&str, Value)> = schemas
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        doc_with_schemas(&borrowed)
    }

    #[test]
    fn resolve_schema_value_follows_long_ref_chains() {
        // The depth budget counts `$ref` hops, not JSON nesting: a leaf twelve
        // references deep (twice the renderer's nesting cap in JSON levels)
        // must still be materialised so the diff can see it change.
        let root = schema(json!({"$ref": "#/components/schemas/L0"}));
        let leaf = "/properties/next".repeat(12) + "/type";

        let old = resolve_schema_value(&root, &chain_doc(12, "string"));
        let new = resolve_schema_value(&root, &chain_doc(12, "integer"));

        assert_eq!(old.pointer(&leaf), Some(&json!("string")));
        assert_eq!(new.pointer(&leaf), Some(&json!("integer")));
        assert_ne!(old, new);
        assert!(!old.to_string().contains("$ref"));
    }

    #[test]
    fn resolve_schema_value_stops_after_max_ref_hops() {
        let root = schema(json!({"$ref": "#/components/schemas/L0"}));
        let resolved = resolve_schema_value(&root, &chain_doc(70, "string"));

        // The 64th hop is expanded; the 65th is kept as a literal pointer.
        let last_expanded = "/properties/next".repeat(63) + "/type";
        assert_eq!(resolved.pointer(&last_expanded), Some(&json!("object")));
        let first_kept = "/properties/next".repeat(64);
        assert_eq!(
            resolved.pointer(&first_kept),
            Some(&json!({"$ref": "#/components/schemas/L64"}))
        );
    }

    #[test]
    fn canonicalize_makes_required_order_irrelevant() {
        let a = canonical(json!({"type": "object", "required": ["b", "a"]}));
        let b = canonical(json!({"type": "object", "required": ["a", "b"]}));
        assert_eq!(a, b);
    }

    #[test]
    fn canonicalize_makes_enum_order_irrelevant() {
        let a = canonical(json!({"type": "string", "enum": ["x", "y"]}));
        let b = canonical(json!({"type": "string", "enum": ["y", "x"]}));
        assert_eq!(a, b);
    }

    #[test]
    fn canonicalize_ignores_description_only_changes() {
        let a = canonical(json!({
            "type": "object",
            "title": "Old",
            "description": "Old words",
            "example": {"id": 1},
            "x-internal": true,
            "properties": {"id": {"type": "string", "description": "Old id"}}
        }));
        let b = canonical(json!({
            "type": "object",
            "title": "New",
            "description": "New words",
            "properties": {"id": {"type": "string", "description": "New id"}}
        }));
        assert_eq!(a, b);
        assert_eq!(
            a,
            json!({"properties": {"id": {"type": "string"}}, "type": "object"})
        );
    }

    #[test]
    fn canonicalize_keeps_schema_examples() {
        let a = canonical(json!({"type": "string", "examples": ["a"], "description": "x"}));
        let b = canonical(json!({"type": "string", "examples": ["b"]}));
        assert_ne!(a, b);
        assert_eq!(a, json!({"examples": ["a"], "type": "string"}));
        assert_eq!(b, json!({"examples": ["b"], "type": "string"}));
    }

    #[test]
    fn resolve_schema_reference_merged_handles_boolean_targets() {
        use super::{resolve_schema_reference_merged, schema_has_overlay_siblings};

        let mut doc = doc_with_schemas(&[
            ("Anything", json!(true)),
            ("Never", json!(false)),
            (
                "Pet",
                json!({"type": "object", "properties": {"id": {"type": "integer"}}}),
            ),
        ]);
        doc.pointer_targets
            .insert("/$defs/Bool".into(), schema(json!(true)));
        doc.pointer_targets
            .insert("/$defs/Never".into(), schema(json!(false)));

        let overlaid = schema(json!({
            "$ref": "#/components/schemas/Anything",
            "description": "overlay",
            "properties": {"x": {"type": "string"}}
        }));
        assert!(schema_has_overlay_siblings(&overlaid));
        let merged =
            resolve_schema_reference_merged("#/components/schemas/Anything", &overlaid, &doc)
                .unwrap();
        assert_eq!(merged.reference, None);
        assert_eq_schema(
            &merged,
            json!({
                "description": "overlay",
                "properties": {"x": {"type": "string"}}
            }),
        );

        let never_sibling = schema(json!({
            "$ref": "#/components/schemas/Never",
            "properties": {"x": {"type": "string"}}
        }));
        let merged =
            resolve_schema_reference_merged("#/components/schemas/Never", &never_sibling, &doc)
                .unwrap();
        assert_eq!(merged.bool_schema, Some(false));
        assert_eq!(merged.reference, None);

        // A pointer target behaves the same way.
        let pointer_sibling = schema(json!({
            "$ref": "#/$defs/Bool",
            "description": "overlay"
        }));
        let merged =
            resolve_schema_reference_merged("#/$defs/Bool", &pointer_sibling, &doc).unwrap();
        assert_eq!(merged.reference, None);
        assert_eq!(merged.description.as_deref(), Some("overlay"));
        let pointer_never = schema(json!({
            "$ref": "#/$defs/Never",
            "description": "overlay"
        }));
        let merged =
            resolve_schema_reference_merged("#/$defs/Never", &pointer_never, &doc).unwrap();
        assert_eq!(merged.bool_schema, Some(false));

        // A bare reference returns the target itself; an annotation-only
        // sibling is not an overlay for the linked one-row path.
        let bare = schema(json!({"$ref": "#/components/schemas/Anything"}));
        assert!(!schema_has_overlay_siblings(&bare));
        let merged =
            resolve_schema_reference_merged("#/components/schemas/Anything", &bare, &doc).unwrap();
        assert_eq!(merged.bool_schema, Some(true));
        let described = schema(json!({
            "$ref": "#/components/schemas/Pet",
            "description": "the pet"
        }));
        assert!(!schema_has_overlay_siblings(&described));
        let merged =
            resolve_schema_reference_merged("#/components/schemas/Pet", &described, &doc).unwrap();
        assert_eq!(merged.description.as_deref(), Some("the pet"));
        assert_eq!(merged.reference, None);
    }

    fn assert_eq_schema(schema: &Schema, expected: Value) {
        assert_eq!(serde_json::to_value(schema).unwrap(), expected);
    }

    /// The overlay as #181 defines it, computed the long way: merge the two
    /// serialized objects key by key (siblings win, `$ref` excepted) and parse
    /// the result. The typed [`Schema::overlay`] must agree with it.
    fn overlay_via_json(target: &Schema, sibling: &Schema) -> Value {
        let Value::Object(mut merged) = serde_json::to_value(target).unwrap() else {
            panic!("an object target");
        };
        let sibling = serde_json::to_value(sibling).unwrap();
        for (key, value) in sibling.as_object().unwrap() {
            if key != "$ref" {
                merged.insert(key.clone(), value.clone());
            }
        }
        let parsed: Schema = serde_json::from_value(Value::Object(merged)).unwrap();
        serde_json::to_value(parsed).unwrap()
    }

    #[test]
    fn typed_overlay_matches_the_serialized_merge() {
        use super::{resolve_schema_reference_merged, schema_has_overlay_siblings};

        let targets = [
            json!({}),
            json!({"type": "object", "description": "target", "title": "T",
                   "properties": {"id": {"type": "integer"}}, "required": ["id"],
                   "additionalProperties": false, "x-kept": 1, "example": {"id": 1}}),
            json!({"type": ["string", "null"], "format": "date", "enum": ["a", null],
                   "const": null, "examples": ["a"], "exclusiveMinimum": 1,
                   "contentEncoding": "base64", "deprecated": true}),
            json!({"$ref": "#/components/schemas/Other", "description": "alias",
                   "nullable": true, "unevaluatedProperties": false}),
            json!({"allOf": [{"type": "string"}], "oneOf": [{"type": "integer"}],
                   "anyOf": [true], "not": {"type": "null"}, "if": {"type": "string"},
                   "then": {"minLength": 1}, "else": false,
                   "prefixItems": [{"type": "string"}], "items": {"type": "integer"},
                   "patternProperties": {"^x": {"type": "string"}},
                   "dependentRequired": {"a": ["b"]}, "unevaluatedItems": {"type": "null"},
                   "contentMediaType": "image/png", "exclusiveMaximum": true}),
        ];
        let siblings = [
            json!({"description": "sibling"}),
            json!({"title": "S", "x-extra": {"a": 1}, "deprecated": false}),
            json!({"type": "object", "nullable": false, "readOnly": true}),
            json!({"type": ["integer", "null"], "format": "int64", "enum": [1],
                   "const": 1, "examples": {"a": 1}, "exclusiveMinimum": true}),
            json!({"properties": {"name": {"type": "string"}}, "required": [],
                   "additionalProperties": {"type": "string"}, "example": null}),
            json!({"allOf": [], "oneOf": [false], "anyOf": [{"$ref": "#/components/schemas/Other"}],
                   "not": true, "if": false, "then": {"type": "string"}, "else": {"type": "null"},
                   "prefixItems": [], "items": false, "patternProperties": {},
                   "dependentRequired": {}, "unevaluatedProperties": {"type": "string"},
                   "unevaluatedItems": false, "contentEncoding": "7bit",
                   "contentMediaType": "text/plain", "exclusiveMaximum": 9}),
        ];
        for target in &targets {
            let doc = doc_with_schemas(&[("Target", target.clone()), ("Other", json!({}))]);
            for sibling in &siblings {
                let mut sibling = sibling.clone();
                sibling["$ref"] = json!("#/components/schemas/Target");
                let sibling = schema(sibling);
                let merged =
                    resolve_schema_reference_merged("#/components/schemas/Target", &sibling, &doc)
                        .unwrap();
                assert_eq!(
                    serde_json::to_value(&*merged).unwrap(),
                    overlay_via_json(&doc.schemas["Target"], &sibling),
                    "target {target} under sibling {}",
                    serde_json::to_value(&sibling).unwrap()
                );

                // The structural sibling test agrees with the serialized keys.
                let serialized = serde_json::to_value(&sibling).unwrap();
                let by_keys = serialized.as_object().unwrap().keys().any(|key| {
                    key != "$ref"
                        && !key.starts_with("x-")
                        && !super::ANNOTATION_KEYS.contains(&key.as_str())
                });
                assert_eq!(
                    schema_has_overlay_siblings(&sibling),
                    by_keys,
                    "{serialized}"
                );
            }
        }
    }

    #[test]
    fn canonicalize_keeps_properties_named_like_annotations() {
        // A field called `description` is data, not an annotation.
        let value = canonical(json!({
            "type": "object",
            "properties": {
                "description": {"type": "string"},
                "x-rate": {"type": "integer"}
            }
        }));
        assert_eq!(
            value.pointer("/properties/description/type"),
            Some(&json!("string"))
        );
        assert_eq!(
            value.pointer("/properties/x-rate/type"),
            Some(&json!("integer"))
        );
    }

    #[test]
    fn canonicalize_sorts_object_keys() {
        let value = canonical(json!({"type": "string", "minimum": 1, "format": "int32"}));
        let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["format", "minimum", "type"]);
    }

    #[test]
    fn clean_for_id_basic_cases() {
        assert_eq!(clean_for_id("Pets_ListPets"), "pets_listpets");
        assert_eq!(clean_for_id("GET /pets"), "get-pets");
        assert_eq!(clean_for_id("list-pets"), "list-pets");
    }

    // Regression test for #15: a single `.replace("--", "-")` left runs of 3+
    // dashes intact; folding must collapse any-length runs to one dash.
    #[test]
    fn clean_for_id_collapses_long_dash_runs() {
        assert_eq!(clean_for_id("a///b"), "a-b");
        assert_eq!(clean_for_id("a / / b"), "a-b");
        assert_eq!(clean_for_id("foo----bar"), "foo-bar");
    }

    #[test]
    fn clean_for_id_trims_edge_dashes() {
        assert_eq!(clean_for_id("/pets/"), "pets");
        assert_eq!(clean_for_id("**bold**"), "bold");
    }
}
