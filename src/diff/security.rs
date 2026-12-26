//! What an operation requires of its caller (#280): the effective `security`
//! of both sides, compared by what a caller has to send rather than by name.
//!
//! # Effective requirement
//!
//! An operation's requirement is its own `security` when it declares one (an
//! empty list means none), else the document's. It is a list of alternatives
//! (OR), each a set of schemes with scopes (AND). `{}` is the alternative that
//! asks for nothing; no `security` at all, or an empty list, means the same.
//!
//! # Schemes
//!
//! Each scheme name is read through the document's `components.securitySchemes`
//! or `securityDefinitions` into the [`Credential`]s that satisfy it, so a
//! renamed scheme with the same definition is no change and one name with
//! another definition is. An OAuth 2.0 scheme is satisfied through any of its
//! flows, so it stands for one alternative per flow. `description`,
//! `bearerFormat` (a hint about the token's format), `x-*` fields and the list
//! of scopes a flow offers are not compared.
//!
//! # Comparison
//!
//! [`fare`] says how the callers of one requirement get on with the other:
//! each alternative they may rely on has to meet some alternative of the other
//! side, which it does when everything asked for there is among what they
//! send. `formal/VimanamProofs/Security.lean` models it and proves that
//! [`Acceptance::Accepted`] leaves no caller behind.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value};

use crate::models::{ApiDocumentation, Endpoint, OperationSurface, SecurityRequirement};

use super::{Change, ChangeKind, EndpointRef};

/// How the callers that met one side's security requirement fare with the
/// other side's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Acceptance {
    /// Some caller sends nothing the other side accepts.
    Refused,
    /// The other side asks for the same kind of credential, but the documents
    /// do not say whether one that callers already have is still good: it now
    /// comes from another URL, or a scheme is not (fully) defined.
    Unclear,
    /// Every caller sends what the other side asks for.
    Accepted,
}

/// A security scheme that a compared requirement uses, with what each document
/// says a caller has to send for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecuritySchemeUse {
    /// The scheme's name in the Security Requirement Object.
    pub name: String,
    /// The compared fields of its definition in the old document: `None` when
    /// the old requirement does not use it, `null` when it is not declared.
    pub old: Option<Value>,
    /// The same for the new document.
    pub new: Option<Value>,
    /// Whether both requirements use the scheme and a caller has to send
    /// something else for it.
    pub changed: bool,
}

/// Most schemes plus scopes compared on one side of an operation, after every
/// OAuth 2.0 scheme is written out per flow. The combinations grow
/// exponentially and comparing is quadratic; past the limit a change is
/// reported as refused in both directions, which is Breaking.
const REQUIREMENT_LIMIT: usize = 512;

/// One credential that satisfies a scheme.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Credential {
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
    /// Not declared (`None`), or not understood: the fields that are written.
    Unknown { definition: Option<String> },
}

/// A scheme as one document defines it.
#[derive(Debug)]
struct Scheme {
    /// Every credential that satisfies it, sorted; never empty.
    credentials: Vec<Credential>,
    /// The compared fields, as the document writes them; `null` when it does
    /// not declare the scheme.
    definition: Value,
}

/// The string fields of a definition that say what a caller sends, in the
/// order they are reported.
const SCHEME_FIELDS: [&str; 6] = ["$ref", "type", "in", "name", "scheme", "openIdConnectUrl"];

/// The URLs of an OAuth 2.0 flow, in the order they are reported.
const FLOW_URLS: [&str; 4] = [
    "authorizationUrl",
    "deviceAuthorizationUrl",
    "tokenUrl",
    "refreshUrl",
];

/// The flows of OpenAPI 3.2 and earlier. A scheme with any other is not
/// understood, which also bounds how many credentials one scheme can have.
const FLOWS: [&str; 5] = [
    "authorizationCode",
    "clientCredentials",
    "deviceAuthorization",
    "implicit",
    "password",
];

impl Scheme {
    fn undeclared() -> Self {
        Scheme {
            credentials: vec![Credential::Unknown { definition: None }],
            definition: Value::Null,
        }
    }

    fn read(written: &Value) -> Self {
        let text = |key: &str| written.get(key).and_then(Value::as_str);
        let mut definition = Map::new();
        for key in SCHEME_FIELDS {
            if let Some(value) = text(key) {
                definition.insert(key.into(), value.into());
            }
        }
        let flows = oauth_flows(written);
        let known = match text("type") {
            _ if definition.contains_key("$ref") => None,
            Some("apiKey") => match (text("in"), text("name")) {
                (Some(location), Some(name)) => Some(vec![Credential::ApiKey {
                    location: location.into(),
                    name: if location == "header" {
                        name.to_ascii_lowercase()
                    } else {
                        name.into()
                    },
                }]),
                _ => None,
            },
            // Swagger 2's name for `type: http`, `scheme: basic`.
            Some("basic") => Some(vec![Credential::Http {
                scheme: "basic".into(),
            }]),
            Some("http") => text("scheme").map(|scheme| {
                vec![Credential::Http {
                    scheme: scheme.to_ascii_lowercase(),
                }]
            }),
            Some("mutualTLS") => Some(vec![Credential::MutualTls]),
            Some("openIdConnect") => text("openIdConnectUrl")
                .map(|url| vec![Credential::OpenIdConnect { url: url.into() }]),
            Some("oauth2") if !flows.is_empty() => {
                definition.insert(
                    "flows".into(),
                    flows
                        .iter()
                        .map(|(flow, urls)| {
                            let urls: Map<String, Value> = FLOW_URLS
                                .iter()
                                .filter_map(|key| {
                                    Some(((*key).to_string(), urls.get(key)?.as_str().into()))
                                })
                                .collect();
                            (flow.clone(), Value::Object(urls))
                        })
                        .collect::<Map<_, _>>()
                        .into(),
                );
                flows
                    .into_iter()
                    .map(|(flow, urls)| {
                        FLOWS
                            .contains(&flow.as_str())
                            .then_some(Credential::OAuth2 { flow, urls })
                    })
                    .collect()
            }
            _ => None,
        };
        let credentials = known.unwrap_or_else(|| {
            // A definition without a single field that is read says as much as
            // none at all.
            let written = (!definition.is_empty())
                .then(|| super::json::canonical_json(&Value::Object(definition.clone())));
            vec![Credential::Unknown {
                definition: written,
            }]
        });
        Scheme {
            credentials,
            definition: Value::Object(definition),
        }
    }
}

/// The flows of an OAuth 2.0 scheme with their URLs, under their OpenAPI 3
/// names. Swagger 2 declares one flow, on the scheme itself.
fn oauth_flows(written: &Value) -> BTreeMap<String, BTreeMap<&'static str, String>> {
    let urls = |flow: &Value| {
        FLOW_URLS
            .into_iter()
            .filter_map(|key| Some((key, flow.get(key)?.as_str()?.to_string())))
            .collect()
    };
    if let Some(flows) = written.get("flows").and_then(Value::as_object) {
        return flows
            .iter()
            .filter(|(name, flow)| !name.starts_with("x-") && flow.is_object())
            .map(|(name, flow)| (name.clone(), urls(flow)))
            .collect();
    }
    written
        .get("flow")
        .and_then(Value::as_str)
        .map(|flow| {
            let name = match flow {
                "application" => "clientCredentials",
                "accessCode" => "authorizationCode",
                same => same,
            };
            BTreeMap::from([(name.to_string(), urls(written))])
        })
        .unwrap_or_default()
}

impl Credential {
    /// Whether a caller that sends `self` for the scheme `held` sends what
    /// `asked`, for the scheme `wanted`, calls for.
    fn meets(&self, held: &str, asked: &Credential, wanted: &str) -> Acceptance {
        // `same` is that nothing is asked for that `self` does not have, and
        // `alike` that the documents leave it open. Two names with different
        // providers are two providers, so only one name can be alike.
        let (same, alike) = match (self, asked) {
            (Credential::OpenIdConnect { url: old }, Credential::OpenIdConnect { url: new }) => {
                (old == new, true)
            }
            (
                Credential::OAuth2 {
                    flow: old_flow,
                    urls: old,
                },
                Credential::OAuth2 {
                    flow: new_flow,
                    urls: new,
                },
            ) => {
                // A caller cannot rely on a refresh URL that it was not given.
                let same = FLOW_URLS.iter().all(|key| {
                    old.get(key) == new.get(key) || (*key == "refreshUrl" && !old.contains_key(key))
                });
                (old_flow == new_flow && same, old_flow == new_flow)
            }
            // Nothing but its name tells what an undeclared scheme is.
            (Credential::Unknown { definition: old }, Credential::Unknown { definition: new }) => {
                (old == new && (old.is_some() || held == wanted), true)
            }
            (Credential::Unknown { .. }, _) | (_, Credential::Unknown { .. }) => (false, true),
            (old, new) => (old == new, false),
        };
        if same {
            Acceptance::Accepted
        } else if alike && held == wanted {
            Acceptance::Unclear
        } else {
            Acceptance::Refused
        }
    }
}

/// What a caller sends for one scheme of an alternative.
#[derive(Debug, Clone, Copy)]
struct Sent<'a> {
    name: &'a str,
    credential: &'a Credential,
    /// Sorted, without duplicates.
    scopes: &'a [String],
}

/// One scheme of an alternative, which any one of its credentials satisfies.
#[derive(Debug)]
struct Need<'a> {
    name: &'a str,
    credentials: &'a [Credential],
    /// Sorted, without duplicates.
    scopes: &'a [String],
}

impl Need<'_> {
    fn met_by(&self, sent: &Sent<'_>) -> Acceptance {
        if !self
            .scopes
            .iter()
            .all(|scope| sent.scopes.binary_search(scope).is_ok())
        {
            return Acceptance::Refused;
        }
        self.credentials
            .iter()
            .map(|asked| sent.credential.meets(sent.name, asked, self.name))
            .max()
            .unwrap_or(Acceptance::Refused)
    }
}

/// How a caller that sends everything in `sent` fares with one alternative.
fn alternative_met(asked: &[Need<'_>], sent: &[Sent<'_>]) -> Acceptance {
    asked
        .iter()
        .map(|need| {
            sent.iter()
                .map(|sent| need.met_by(sent))
                .max()
                .unwrap_or(Acceptance::Refused)
        })
        .min()
        .unwrap_or(Acceptance::Accepted)
}

/// How `callers` fare with the alternatives `asked`: the worst off of them,
/// each by the alternative that suits it best.
fn fare(callers: &[Vec<Sent<'_>>], asked: &[Vec<Need<'_>>]) -> Acceptance {
    callers
        .iter()
        .map(|sent| {
            asked
                .iter()
                .map(|alternative| alternative_met(alternative, sent))
                .max()
                .unwrap_or(Acceptance::Refused)
        })
        .min()
        .unwrap_or(Acceptance::Accepted)
}

/// `written` in the one form equal requirements share: scopes and alternatives
/// sorted, without duplicates and without an alternative that asks for more
/// than another one does. Empty when a caller may send nothing.
fn normalized(written: &[SecurityRequirement]) -> Vec<SecurityRequirement> {
    let alternatives: BTreeSet<SecurityRequirement> = written
        .iter()
        .map(|alternative| {
            alternative
                .iter()
                .map(|(name, scopes)| {
                    let scopes: BTreeSet<&String> = scopes.iter().collect();
                    (name.clone(), scopes.into_iter().cloned().collect())
                })
                .collect()
        })
        .collect();
    if alternatives.iter().any(BTreeMap::is_empty) {
        return Vec::new();
    }
    let size: usize = alternatives.iter().map(size_of).sum();
    if size > REQUIREMENT_LIMIT {
        return alternatives.into_iter().collect();
    }
    let asks_less = |less: &SecurityRequirement, more: &SecurityRequirement| {
        less != more
            && less.iter().all(|(name, scopes)| {
                more.get(name)
                    .is_some_and(|all| scopes.iter().all(|scope| all.binary_search(scope).is_ok()))
            })
    };
    alternatives
        .iter()
        .filter(|more| !alternatives.iter().any(|less| asks_less(less, more)))
        .cloned()
        .collect()
}

/// Schemes plus scopes of an alternative.
fn size_of(alternative: &SecurityRequirement) -> usize {
    alternative.values().map(|scopes| 1 + scopes.len()).sum()
}

/// One document's schemes and its own requirement.
struct Side<'a> {
    schemes: HashMap<&'a str, Scheme>,
    /// Stands for every name the document does not declare.
    undeclared: Scheme,
    /// The document's `security`, normalized.
    inherited: Vec<SecurityRequirement>,
}

impl<'a> Side<'a> {
    fn new(doc: &'a ApiDocumentation) -> Self {
        Side {
            schemes: doc
                .security_definitions
                .iter()
                .map(|(name, written)| (name.as_str(), Scheme::read(written)))
                .collect(),
            undeclared: Scheme::undeclared(),
            inherited: normalized(doc.security.as_deref().unwrap_or_default()),
        }
    }

    fn scheme(&self, name: &str) -> &Scheme {
        self.schemes.get(name).unwrap_or(&self.undeclared)
    }

    /// The alternatives of a normalized requirement.
    fn needs<'r>(&'r self, requirement: &'r [SecurityRequirement]) -> Vec<Vec<Need<'r>>> {
        if requirement.is_empty() {
            return vec![Vec::new()];
        }
        requirement
            .iter()
            .map(|alternative| {
                alternative
                    .iter()
                    .map(|(name, scopes)| Need {
                        name,
                        credentials: &self.scheme(name).credentials,
                        scopes,
                    })
                    .collect()
            })
            .collect()
    }

    /// What each caller of a requirement may send: one entry per alternative
    /// and choice of OAuth 2.0 flows; `None` past [`REQUIREMENT_LIMIT`].
    fn callers<'r>(alternatives: &[Vec<Need<'r>>]) -> Option<Vec<Vec<Sent<'r>>>> {
        let mut callers = Vec::new();
        let mut size = 0usize;
        for needs in alternatives {
            let choices = needs.iter().try_fold(1usize, |product, need| {
                product.checked_mul(need.credentials.len())
            })?;
            let written: usize = needs.iter().map(|need| 1 + need.scopes.len()).sum();
            size = choices
                .checked_mul(written)
                .and_then(|more| size.checked_add(more))
                .filter(|&size| size <= REQUIREMENT_LIMIT)?;
            let mut chosen: Vec<Vec<Sent<'r>>> = vec![Vec::new()];
            for need in needs {
                chosen = chosen
                    .iter()
                    .flat_map(|sent| {
                        need.credentials.iter().map(move |credential| {
                            let mut sent = sent.clone();
                            sent.push(Sent {
                                name: need.name,
                                credential,
                                scopes: need.scopes,
                            });
                            sent
                        })
                    })
                    .collect();
            }
            callers.extend(chosen);
        }
        Some(callers)
    }
}

/// The security schemes and requirements of both documents, read once for the
/// whole diff.
pub(super) struct Security<'a> {
    old: Side<'a>,
    new: Side<'a>,
    /// Whether every scheme asks for the same in both documents.
    same_schemes: bool,
    /// The change of an operation that inherits its requirement on both sides.
    inherited: Option<ChangeKind>,
}

impl<'a> Security<'a> {
    pub(super) fn new(old: &'a ApiDocumentation, new: &'a ApiDocumentation) -> Self {
        let (old, new) = (Side::new(old), Side::new(new));
        let mut security = Security {
            same_schemes: old.schemes.len() == new.schemes.len()
                && old.schemes.iter().all(|(name, scheme)| {
                    new.schemes
                        .get(name)
                        .is_some_and(|other| scheme.credentials == other.credentials)
                }),
            old,
            new,
            inherited: None,
        };
        security.inherited = security.compare(&security.old.inherited, &security.new.inherited);
        security
    }

    /// Appends the operation's security change, if there is one.
    pub(super) fn diff_endpoint(
        &self,
        endpoint: &EndpointRef,
        old: &Endpoint,
        new: &Endpoint,
        changes: &mut Vec<Change>,
    ) {
        let kind = if old.security.is_none() && new.security.is_none() {
            self.inherited.clone()
        } else if self.same_schemes && old.security == new.security {
            None
        } else {
            let own = |endpoint: &Endpoint| endpoint.security.as_deref().map(normalized);
            self.compare(
                own(old).as_ref().unwrap_or(&self.old.inherited),
                own(new).as_ref().unwrap_or(&self.new.inherited),
            )
        };
        let Some(mut kind) = kind else { return };
        if let ChangeKind::SecurityChanged { inherited, .. } = &mut kind {
            *inherited = new.surface == OperationSurface::Webhook
                && (old.security.is_none() || new.security.is_none());
        }
        changes.push(Change {
            endpoint: endpoint.clone(),
            kind,
        });
    }

    /// The change between two normalized requirements, `None` when callers of
    /// each meet the other.
    fn compare(
        &self,
        old: &[SecurityRequirement],
        new: &[SecurityRequirement],
    ) -> Option<ChangeKind> {
        let schemes = self.schemes(old, new);
        // Holds past the limit too, where nothing else is compared.
        if old == new && schemes.iter().all(|scheme| !scheme.changed) {
            return None;
        }
        let (old_needs, new_needs) = (self.old.needs(old), self.new.needs(new));
        let (old_callers, new_callers) =
            match (Side::callers(&old_needs), Side::callers(&new_needs)) {
                (Some(old), Some(new)) => (fare(&old, &new_needs), fare(&new, &old_needs)),
                _ => (Acceptance::Refused, Acceptance::Refused),
            };
        if (old_callers, new_callers) == (Acceptance::Accepted, Acceptance::Accepted) {
            return None;
        }
        Some(ChangeKind::SecurityChanged {
            old: old.to_vec(),
            new: new.to_vec(),
            schemes,
            old_callers,
            new_callers,
            inherited: false,
        })
    }

    /// The schemes either requirement uses, by name.
    fn schemes(
        &self,
        old: &[SecurityRequirement],
        new: &[SecurityRequirement],
    ) -> Vec<SecuritySchemeUse> {
        fn names(requirement: &[SecurityRequirement]) -> BTreeSet<&str> {
            requirement
                .iter()
                .flat_map(|alternative| alternative.keys().map(String::as_str))
                .collect()
        }
        let (old, new) = (names(old), names(new));
        old.union(&new)
            .map(|&name| {
                let before = old.contains(name).then(|| self.old.scheme(name));
                let after = new.contains(name).then(|| self.new.scheme(name));
                SecuritySchemeUse {
                    name: name.to_string(),
                    changed: before
                        .zip(after)
                        .is_some_and(|(before, after)| before.credentials != after.credentials),
                    old: before.map(|scheme| scheme.definition.clone()),
                    new: after.map(|scheme| scheme.definition.clone()),
                }
            })
            .collect()
    }
}
