//! Security schemes as the documents define them: what a caller sends for one,
//! and the fields that only tell renames apart.

use std::collections::BTreeMap;

use indexmap::{IndexMap, IndexSet};
use serde_json::{Map, Value};

use super::Acceptance;
use super::details::{MAX_REQUIREMENT_JSON, bounded, bounded_value, digest, limited};
use super::text::{Few, excerpt, shared_start};
use crate::diff::json::canonical_json;
use crate::models::SecurityDefinition;
use crate::utils::scalar_text;

/// One credential that satisfies a scheme. Texts are [`bounded`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Credential {
    /// An API key, where and under which name (lowercase for a header, whose
    /// name is case-insensitive).
    ApiKey { location: String, name: String },
    /// An HTTP authentication scheme, lowercase (RFC 9110 §11.1).
    Http { scheme: String },
    /// A client certificate.
    MutualTls,
    /// A token of the OpenID provider at this discovery URL.
    OpenIdConnect { url: String },
    /// A token obtained through one OAuth 2.0 flow, with the flow's URLs.
    OAuth2 {
        flow: String,
        urls: BTreeMap<&'static str, String>,
    },
    /// Not declared (`None`), or not understood: the SHA-256 of what is
    /// written.
    Unknown { definition: Option<String> },
}

/// A scheme as one document defines it.
#[derive(Debug)]
pub(super) struct Scheme {
    /// Every credential that satisfies it, sorted; never empty.
    pub credentials: Vec<Credential>,
    /// Not compared, except to tell a rename.
    pub bearer_format: Option<String>,
    /// The fields that are read, as the document writes them; `null` when it
    /// does not declare the scheme.
    pub definition: Value,
    /// The same with long texts [`bounded`], as JSON reports it.
    pub json: Value,
    /// Bytes of `json`, and the SHA-256 of them.
    pub json_size: usize,
    pub json_digest: String,
}

/// The fields of a definition that say what a caller sends, in the order they
/// are reported.
const SCHEME_FIELDS: [&str; 6] = ["$ref", "type", "in", "name", "scheme", "openIdConnectUrl"];

/// The URLs of an OAuth 2.0 flow, in the order they are reported.
const FLOW_URLS: [&str; 4] = [
    "authorizationUrl",
    "deviceAuthorizationUrl",
    "tokenUrl",
    "refreshUrl",
];

/// The flows of OpenAPI 3.2 and earlier, with the URLs they need. A scheme with
/// any other is not understood, which also bounds how many credentials one
/// scheme can have.
const FLOWS: [(&str, &[&str]); 5] = [
    ("authorizationCode", &["authorizationUrl", "tokenUrl"]),
    ("clientCredentials", &["tokenUrl"]),
    (
        "deviceAuthorization",
        &["deviceAuthorizationUrl", "tokenUrl"],
    ),
    ("implicit", &["authorizationUrl"]),
    ("password", &["tokenUrl"]),
];

/// The text of a value: a string's own, else its JSON.
fn text_of(value: &Value) -> String {
    match scalar_text(value) {
        Some(text) => text.into_owned(),
        None => canonical_json(value),
    }
}

/// Whether a field says nothing about what a caller sends, in any definition.
fn is_note(field: &str) -> bool {
    field.starts_with("x-") || matches!(field, "description" | "scopes")
}

impl Scheme {
    pub(super) fn undeclared() -> Self {
        Self::new(
            vec![Credential::Unknown { definition: None }],
            None,
            Value::Null,
        )
    }

    fn new(credentials: Vec<Credential>, bearer_format: Option<String>, definition: Value) -> Self {
        let json = bounded_texts(&definition);
        let text = canonical_json(&json);
        Scheme {
            credentials,
            bearer_format,
            definition,
            json_size: text.len(),
            json_digest: digest(&json),
            json,
        }
    }

    pub(super) fn read(written: &Value) -> Self {
        let full = |key: &str| scalar_text(written.get(key)?);
        let text = |key: &str| full(key).map(|text| bounded(&text).into_owned());
        let mut definition: Map<String, Value> = SCHEME_FIELDS
            .iter()
            .filter_map(|key| Some(((*key).to_string(), full(key)?.into())))
            .collect();
        let kind = text("type");
        let flows = (kind.as_deref() == Some("oauth2")).then(|| Flows::read(written));
        if let Some(flows) = &flows {
            definition.extend(flows.written.clone().map(|flows| ("flows".into(), flows)));
        }
        let known = match kind.as_deref() {
            _ if definition.contains_key("$ref") => None,
            Some("apiKey") => text("in").zip(full("name")).map(|(location, name)| {
                let name = if location == "header" {
                    bounded(&name.to_ascii_lowercase()).into_owned()
                } else {
                    bounded(&name).into_owned()
                };
                vec![Credential::ApiKey { location, name }]
            }),
            // Swagger 2's name for `type: http`, `scheme: basic`.
            Some("basic") => Some(vec![Credential::Http {
                scheme: "basic".into(),
            }]),
            Some("http") => full("scheme").map(|scheme| {
                vec![Credential::Http {
                    scheme: bounded(&scheme.to_ascii_lowercase()).into_owned(),
                }]
            }),
            Some("mutualTLS") => Some(vec![Credential::MutualTls]),
            Some("openIdConnect") => {
                text("openIdConnectUrl").map(|url| vec![Credential::OpenIdConnect { url }])
            }
            _ => flows.as_ref().and_then(|flows| flows.understood.clone()),
        };
        let bearer_format = full("bearerFormat");
        let credentials = known.unwrap_or_else(|| {
            // Any field may matter to a scheme that is not understood.
            let one_flow = flows.is_some_and(|flows| flows.on_the_scheme);
            for (key, value) in written.as_object().into_iter().flatten() {
                let read = definition.contains_key(key)
                    || (key == "bearerFormat" && bearer_format.is_some())
                    || (one_flow && (key == "flow" || FLOW_URLS.contains(&key.as_str())));
                if !read && !is_note(key) && !value.is_null() {
                    definition.insert(key.clone(), text_of(value).into());
                }
            }
            // A definition without a single field that is read says as much as
            // none at all.
            let written = (!definition.is_empty()).then(|| digest(&definition.clone().into()));
            vec![Credential::Unknown {
                definition: written,
            }]
        });
        if let Some(format) = &bearer_format {
            definition.insert("bearerFormat".into(), format.as_ref().into());
        }
        let bearer_format = bearer_format.map(|format| bounded(&format).into_owned());
        Self::new(credentials, bearer_format, definition.into())
    }

    /// Whether the definition is complete, so that another scheme can be told
    /// to be the same.
    pub(super) fn is_complete(&self) -> bool {
        self.credentials.iter().all(|credential| match credential {
            Credential::Unknown { .. } => false,
            Credential::OAuth2 { flow, urls } => FLOWS
                .iter()
                .find(|(name, _)| name == flow)
                .is_some_and(|(_, needed)| needed.iter().all(|url| urls.contains_key(url))),
            _ => true,
        })
    }
}

/// `definition` with every text in it [`bounded`].
fn bounded_texts(definition: &Value) -> Value {
    match definition {
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| (bounded(key).into_owned(), bounded_texts(value)))
            .collect::<Map<_, _>>()
            .into(),
        Value::String(text) => bounded(text).into(),
        other => other.clone(),
    }
}

/// The flows of an OAuth 2.0 scheme, under their OpenAPI 3 names. Swagger 2
/// declares one flow, on the scheme itself.
struct Flows {
    /// The flows with their URLs, as they are reported. What is not an object
    /// is kept as its JSON text.
    written: Option<Value>,
    /// One credential per flow, `None` unless all of them are understood.
    understood: Option<Vec<Credential>>,
    /// Whether this is Swagger 2's one flow.
    on_the_scheme: bool,
}

/// The OpenAPI 3 name of a Swagger 2 flow.
fn flow_name(flow: &str) -> &str {
    match flow {
        "application" => "clientCredentials",
        "accessCode" => "authorizationCode",
        same => same,
    }
}

/// The URL that a flow has under `key`.
fn flow_url(flow: &Value, key: &str) -> Option<String> {
    flow.get(key).filter(|url| !url.is_null()).map(text_of)
}

impl Flows {
    fn read(written: &Value) -> Self {
        let on_the_scheme = written.get("flows").is_none();
        let flows: BTreeMap<&str, &Value> = match written.get("flows") {
            Some(Value::Object(flows)) => flows
                .iter()
                .filter(|(name, _)| !name.starts_with("x-"))
                .map(|(name, flow)| (name.as_str(), flow))
                .collect(),
            Some(other) => {
                return Flows {
                    written: Some(canonical_json(other).into()),
                    understood: None,
                    on_the_scheme,
                };
            }
            None => written
                .get("flow")
                .and_then(Value::as_str)
                .map(|flow| (flow_name(flow), written))
                .into_iter()
                .collect(),
        };
        let mut reported = Map::new();
        let mut understood = Some(Vec::new());
        for (name, flow) in flows {
            let Some(fields) = flow.as_object() else {
                understood = None;
                reported.insert(name.into(), canonical_json(flow).into());
                continue;
            };
            let mut shown = Map::new();
            let mut urls = BTreeMap::new();
            for key in FLOW_URLS {
                if let Some(url) = flow_url(flow, key) {
                    urls.insert(key, bounded(&url).into_owned());
                    shown.insert(key.into(), url.into());
                }
            }
            if FLOWS.iter().any(|(known, _)| *known == name) {
                if let Some(understood) = &mut understood {
                    understood.push(Credential::OAuth2 {
                        flow: name.into(),
                        urls,
                    });
                }
            } else {
                understood = None;
                if !on_the_scheme {
                    for (key, value) in fields {
                        if !is_note(key) && !value.is_null() && !shown.contains_key(key) {
                            shown.insert(key.clone(), text_of(value).into());
                        }
                    }
                }
            }
            reported.insert(name.into(), shown.into());
        }
        Flows {
            understood: understood.filter(|flows| !flows.is_empty()),
            written: (!reported.is_empty()).then(|| reported.into()),
            on_the_scheme,
        }
    }
}

impl Credential {
    /// Whether a caller that sends `self` for a scheme sends what `asked` calls
    /// for, when the two are one scheme.
    pub(super) fn meets(&self, asked: &Credential) -> Acceptance {
        match (self, asked) {
            (held, asked) if held == asked => Acceptance::Accepted,
            (
                Credential::OAuth2 {
                    flow: held,
                    urls: old,
                },
                Credential::OAuth2 {
                    flow: asked,
                    urls: new,
                },
            ) if held == asked => {
                // A caller cannot rely on a refresh URL that it was not given.
                let same = FLOW_URLS.iter().all(|key| {
                    old.get(key) == new.get(key) || (*key == "refreshUrl" && !old.contains_key(key))
                });
                if same {
                    Acceptance::Accepted
                } else {
                    Acceptance::Unclear
                }
            }
            (Credential::OpenIdConnect { .. }, Credential::OpenIdConnect { .. })
            | (Credential::Unknown { .. }, _)
            | (_, Credential::Unknown { .. }) => Acceptance::Unclear,
            _ => Acceptance::Refused,
        }
    }
}

// ── fields that are not compared ────────────────────────────────────────────

/// The fields of a scheme that [`Scheme::credentials`] and `bearerFormat` leave
/// out, by their path: `description`, `x-*`, the scopes of a flow, fields of
/// other types or of later OpenAPI versions, and what stands beside a `$ref`.
/// A `/` or `~` in a name is escaped as in a JSON pointer.
fn uncompared<'a>(
    name: &str,
    definitions: &'a IndexMap<String, SecurityDefinition>,
) -> BTreeMap<String, &'a Value> {
    let mut found = BTreeMap::new();
    let mut add = |path: &[&str], value: &'a Value| {
        let escaped = path
            .iter()
            .map(|part| part.replace('~', "~0").replace('/', "~1"));
        let path = escaped.collect::<Vec<_>>().join("/");
        found.entry(path).or_insert(value);
    };
    let Some(mut at) = definitions.get(name) else {
        return found;
    };
    // The nearest reference comes first. A chain has no more links than there
    // are schemes.
    for _ in 0..definitions.len() {
        let Some((next, beside)) = &at.reference else {
            break;
        };
        for (key, value) in beside {
            add(&[key], value);
        }
        match definitions.get(next) {
            Some(next) => at = next,
            None => break,
        }
    }
    let written = &*at.definition;
    let kind = written
        .get("type")
        .and_then(scalar_text)
        .unwrap_or_default();
    let flows = written.get("flows").and_then(Value::as_object);
    let one_flow = written
        .get("flow")
        .and_then(Value::as_str)
        .filter(|_| kind == "oauth2" && flows.is_none());
    let compared: &[&str] = match &*kind {
        "apiKey" => &["type", "in", "name", "bearerFormat"],
        "http" => &["type", "scheme", "bearerFormat"],
        "openIdConnect" => &["type", "openIdConnectUrl", "bearerFormat"],
        _ => &["type", "bearerFormat"],
    };
    for (key, value) in written.as_object().into_iter().flatten() {
        let key = key.as_str();
        match (key, one_flow) {
            _ if compared.contains(&key) && scalar_text(value).is_some() => {}
            ("flow", Some(_)) => {}
            (url, Some(_)) if FLOW_URLS.contains(&url) && !value.is_null() => {}
            ("scopes", Some(flow)) => add(&["flows", flow_name(flow), "scopes"], value),
            ("flows", _) if kind == "oauth2" && flows.is_some() => {}
            _ => add(&[key], value),
        }
    }
    for (name, flow) in flows.into_iter().flatten().filter(|_| kind == "oauth2") {
        match flow.as_object() {
            Some(fields) if !name.starts_with("x-") => {
                for (key, value) in fields {
                    if !FLOW_URLS.contains(&key.as_str()) || value.is_null() {
                        add(&["flows", name, key], value);
                    }
                }
            }
            _ => add(&["flows", name], flow),
        }
    }
    found
}

/// How two schemes with one compared definition differ in their other fields.
#[derive(Debug, PartialEq)]
pub(super) struct OtherFields {
    /// The differing fields of the old and of the new scheme, by path, as JSON
    /// reports them.
    pub json: [Value; 2],
    pub shown: Few<FieldDifference>,
}

/// A field that is not the same in two definitions, its values from shortly
/// before they differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FieldDifference {
    pub path: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

impl FieldDifference {
    fn new(path: &str, old: Option<&str>, new: Option<&str>) -> Self {
        let start = match (old, new) {
            (Some(old), Some(new)) => shared_start(old, new),
            _ => 0,
        };
        let shown = |text: Option<&str>| text.map(|text| excerpt(text, &[start]));
        FieldDifference {
            path: excerpt(path, &[]),
            old: shown(old),
            new: shown(new),
        }
    }
}

/// What the old scheme `old` and the new scheme `new` say differently beside
/// what is compared; `None` when their definitions are the same altogether.
pub(super) fn other_fields(
    old: (&str, &IndexMap<String, SecurityDefinition>),
    new: (&str, &IndexMap<String, SecurityDefinition>),
) -> Option<OtherFields> {
    let mut sides = [uncompared(old.0, old.1), uncompared(new.0, new.1)];
    let equal: Vec<String> = sides[0]
        .iter()
        .filter(|(path, value)| sides[1].get(*path) == Some(value))
        .map(|(path, _)| path.clone())
        .collect();
    for path in &equal {
        sides.iter_mut().for_each(|side| {
            side.remove(path);
        });
    }
    if sides.iter().all(BTreeMap::is_empty) {
        return None;
    }
    let paths: std::collections::BTreeSet<&String> =
        sides[0].keys().chain(sides[1].keys()).collect();
    let shown = paths.iter().map(|path| {
        let [old, new] = [0, 1].map(|side: usize| sides[side].get(*path));
        let mut texts = [old, new].map(|value| value.map(|value| text_of(value)));
        // `5` and `"5"`.
        if texts[0] == texts[1] {
            texts = [old, new].map(|value| value.map(|value| canonical_json(value)));
        }
        FieldDifference::new(path, texts[0].as_deref(), texts[1].as_deref())
    });
    Some(OtherFields {
        shown: Few::of(paths.len(), shown),
        json: sides.map(|side| {
            let fields = side
                .iter()
                .map(|(path, value)| (bounded(path).into_owned(), bounded_value(value)));
            limited(fields.collect::<Map<_, _>>().into(), MAX_REQUIREMENT_JSON)
        }),
    })
}

// ── changed definitions ─────────────────────────────────────────────────────

/// How the definition of a scheme changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DefinitionChange {
    /// Both documents define it.
    Fields(Few<FieldDifference>),
    /// One of them does not.
    Whole(Definition, Definition),
}

/// The definition of a scheme that the other document does not define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Definition {
    Undeclared,
    Empty,
    /// The path and value of its fields.
    Fields(Few<(String, String)>),
}

impl DefinitionChange {
    pub(super) fn new(old: &Scheme, new: &Scheme) -> Self {
        /// The fields of a definition by their path, in order.
        fn fields<'a>(value: &'a Value, path: String, found: &mut IndexMap<String, &'a str>) {
            match value {
                Value::Object(map) if path.is_empty() || !map.is_empty() => {
                    for (key, value) in map {
                        let path = match path.as_str() {
                            "" => key.clone(),
                            path => format!("{path}.{key}"),
                        };
                        fields(value, path, found);
                    }
                }
                Value::String(text) => {
                    found.insert(path, text);
                }
                _ => {
                    found.insert(path, "{}");
                }
            }
        }
        let [before, after] = [old, new].map(|scheme| {
            let mut found = IndexMap::new();
            if scheme.definition.is_object() {
                fields(&scheme.definition, String::new(), &mut found);
            }
            found
        });
        if before.is_empty() || after.is_empty() {
            let whole = |scheme: &Scheme, found: &IndexMap<String, &str>| {
                if scheme.definition.is_null() {
                    Definition::Undeclared
                } else if found.is_empty() {
                    Definition::Empty
                } else {
                    let fields = found
                        .iter()
                        .map(|(path, text)| (excerpt(path, &[]), excerpt(text, &[])));
                    Definition::Fields(Few::of(found.len(), fields))
                }
            };
            return DefinitionChange::Whole(whole(old, &before), whole(new, &after));
        }
        let paths: IndexSet<&String> = before.keys().chain(after.keys()).collect();
        let changed: Vec<&String> = paths
            .into_iter()
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        let shown = changed.iter().map(|path| {
            let [old, new] = [&before, &after].map(|found| found.get(*path).copied());
            FieldDifference::new(path, old, new)
        });
        DefinitionChange::Fields(Few::of(changed.len(), shown))
    }
}
