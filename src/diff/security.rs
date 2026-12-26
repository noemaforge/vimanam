//! What an operation requires of its caller (#280): the effective `security`
//! of both sides, compared by which credentials a caller has to send.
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
//! A scheme's name is its identity: documents declare one definition under
//! several names for different audiences (a user's and an administrator's
//! bearer token). [`renames`] is the one exception. It pairs the names that
//! only one document declares, by definition, over the whole document, so that
//! every operation reads a rename the same way.
//!
//! For one scheme, the definition says what a caller sends: each is read
//! through the document's `components.securitySchemes` or
//! `securityDefinitions` into the [`Credential`]s that satisfy it. An OAuth 2.0
//! scheme is satisfied through any of its flows, so it stands for one
//! alternative per flow. `description`, `x-*` fields and the list of scopes a
//! flow offers are not compared, and `bearerFormat`, a hint about the token,
//! only for renames.
//!
//! # Comparison
//!
//! [`fare`] says how the callers of one requirement get on with the other:
//! each alternative they may rely on has to meet some alternative of the other
//! side, which it does when everything asked for there is among what they
//! send. `formal/VimanamProofs/Security.lean` models it and proves that
//! [`Acceptance::Accepted`] leaves no caller behind.
//!
//! # Size
//!
//! A document of 100 KB can hold a requirement of 500 alternatives and 3,000
//! operations that inherit it. Operations with the same pair of requirements
//! share one [`SecurityChange`], equal definitions one [`Scheme`], and what a
//! record repeats is bounded (`super::json::security_details`).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::models::{ApiDocumentation, Endpoint, OperationSurface, SecurityRequirement};
use crate::utils::scalar_text;

use super::json::{bounded, canonical_json, security_details};
use super::{Change, ChangeKind, EndpointRef};

/// How the callers that met one side's security requirement fare with the
/// other side's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Acceptance {
    /// Some caller sends nothing the other side accepts.
    Refused,
    /// The documents do not say whether a credential that callers already have
    /// is still good: it now comes from another URL, a scheme is not (fully)
    /// defined, or several schemes with one definition were renamed at once.
    Unclear,
    /// Every caller sends what the other side asks for.
    Accepted,
}

/// A changed security requirement.
#[derive(Debug, Clone, PartialEq)]
pub struct SecurityChange {
    /// The old effective requirement, normalized: alternatives, schemes and
    /// scopes sorted, without duplicates or alternatives that ask for more
    /// than another one. Empty when a caller may send nothing.
    pub old: Arc<[SecurityRequirement]>,
    /// The new effective requirement, normalized likewise.
    pub new: Arc<[SecurityRequirement]>,
    /// The schemes either requirement uses, by name.
    pub schemes: Vec<SecuritySchemeUse>,
    /// How callers of the old requirement fare with the new one.
    pub old_callers: Acceptance,
    /// How callers of the new requirement fare with the old one, which is what
    /// counts for a webhook: there the API provider is the caller.
    pub new_callers: Acceptance,
    /// Whether a side was too large to compare, so that the change counts as
    /// refused both ways.
    pub limited: bool,
    /// What a JSON record says of all this but `limited`.
    pub(super) details: Map<String, Value>,
}

#[cfg(test)]
impl SecurityChange {
    /// A change with nothing but what its severity depends on.
    pub(super) fn rated(old_callers: Acceptance, new_callers: Acceptance) -> Arc<Self> {
        Arc::new(SecurityChange {
            old: Arc::new([]),
            new: Arc::new([]),
            schemes: Vec::new(),
            old_callers,
            new_callers,
            limited: false,
            details: Map::new(),
        })
    }
}

/// A security scheme that a compared requirement uses, with what each document
/// says a caller has to send for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecuritySchemeUse {
    /// The scheme's name in the Security Requirement Object.
    pub name: String,
    /// The compared fields of its definition in the old document: `None` when
    /// the old requirement does not use it, `null` when it is not declared.
    pub old: Option<Arc<Value>>,
    /// The same for the new document.
    pub new: Option<Arc<Value>>,
    /// Whether both requirements use the scheme and a caller has to send
    /// something else for it.
    pub changed: bool,
    /// The scheme of the old requirement that this is under a new name.
    pub renamed_from: Option<String>,
    /// Whether this and a scheme of the other requirement with the same
    /// definition may be one, or not: several such schemes were renamed.
    pub perhaps_renamed: bool,
}

/// Most schemes plus scopes compared on one side of an operation, after every
/// OAuth 2.0 scheme is written out per flow. The combinations grow
/// exponentially and comparing is quadratic; past the limit a change is
/// reported as refused in both directions, which is Breaking.
pub(super) const REQUIREMENT_LIMIT: usize = 512;

/// One credential that satisfies a scheme.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

/// A scheme as one document defines it. Texts are [`bounded`].
#[derive(Debug)]
struct Scheme {
    /// Every credential that satisfies it, sorted; never empty.
    credentials: Vec<Credential>,
    /// Not compared, except to tell a rename.
    bearer_format: Option<String>,
    /// The fields that are read, as the document writes them; `null` when it
    /// does not declare the scheme.
    definition: Arc<Value>,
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

impl Scheme {
    fn undeclared() -> Self {
        Scheme {
            credentials: vec![Credential::Unknown { definition: None }],
            bearer_format: None,
            definition: Arc::new(Value::Null),
        }
    }

    fn read(written: &Value) -> Self {
        let text = |key: &str| {
            let text = scalar_text(written.get(key)?)?;
            Some(bounded(&text).into_owned())
        };
        let mut definition: Map<String, Value> = SCHEME_FIELDS
            .iter()
            .filter_map(|key| Some(((*key).to_string(), text(key)?.into())))
            .collect();
        let kind = text("type");
        let flows = (kind.as_deref() == Some("oauth2")).then(|| Flows::read(written));
        if let Some(flows) = &flows {
            definition.extend(flows.written.clone().map(|flows| ("flows".into(), flows)));
        }
        let known = match kind.as_deref() {
            _ if definition.contains_key("$ref") => None,
            Some("apiKey") => text("in").zip(text("name")).map(|(location, name)| {
                let name = if location == "header" {
                    name.to_ascii_lowercase()
                } else {
                    name
                };
                vec![Credential::ApiKey { location, name }]
            }),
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
            Some("openIdConnect") => {
                text("openIdConnectUrl").map(|url| vec![Credential::OpenIdConnect { url }])
            }
            _ => flows.and_then(|flows| flows.understood),
        };
        let credentials = known.unwrap_or_else(|| {
            // A definition without a single field that is read says as much as
            // none at all.
            let written =
                (!definition.is_empty()).then(|| canonical_json(&definition.clone().into()));
            vec![Credential::Unknown {
                definition: written,
            }]
        });
        let bearer_format = text("bearerFormat");
        if let Some(format) = &bearer_format {
            definition.insert("bearerFormat".into(), format.as_str().into());
        }
        Scheme {
            credentials,
            bearer_format,
            definition: Arc::new(definition.into()),
        }
    }

    /// Whether the definition is complete, so that another scheme can be told
    /// to be the same.
    fn is_complete(&self) -> bool {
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

/// The flows of an OAuth 2.0 scheme, under their OpenAPI 3 names. Swagger 2
/// declares one flow, on the scheme itself.
struct Flows {
    /// The flows with their URLs, as they are reported. What is not an object
    /// is kept as its JSON text.
    written: Option<Value>,
    /// One credential per flow, `None` unless all of them are understood.
    understood: Option<Vec<Credential>>,
}

impl Flows {
    fn read(written: &Value) -> Self {
        let flows: BTreeMap<&str, &Value> = match written.get("flows") {
            Some(Value::Object(flows)) => flows
                .iter()
                .filter(|(name, _)| !name.starts_with("x-"))
                .map(|(name, flow)| (name.as_str(), flow))
                .collect(),
            Some(other) => {
                return Flows {
                    written: Some(bounded(&canonical_json(other)).into()),
                    understood: None,
                };
            }
            None => written
                .get("flow")
                .and_then(Value::as_str)
                .map(|flow| match flow {
                    "application" => "clientCredentials",
                    "accessCode" => "authorizationCode",
                    same => same,
                })
                .map(|flow| (flow, written))
                .into_iter()
                .collect(),
        };
        let mut reported = Map::new();
        let mut understood = Some(Vec::new());
        for (name, flow) in flows {
            if !flow.is_object() {
                understood = None;
                reported.insert(name.into(), bounded(&canonical_json(flow)).into());
                continue;
            }
            let urls: BTreeMap<&'static str, String> = FLOW_URLS
                .into_iter()
                .filter_map(|key| {
                    let url = scalar_text(flow.get(key)?)?;
                    Some((key, bounded(&url).into_owned()))
                })
                .collect();
            let shown: Map<String, Value> = FLOW_URLS
                .iter()
                .filter_map(|key| Some(((*key).to_string(), urls.get(key)?.as_str().into())))
                .collect();
            reported.insert(name.into(), shown.into());
            if !FLOWS.iter().any(|(known, _)| *known == name) {
                understood = None;
            }
            if let Some(understood) = &mut understood {
                understood.push(Credential::OAuth2 {
                    flow: name.into(),
                    urls,
                });
            }
        }
        Flows {
            understood: understood.filter(|flows| !flows.is_empty()),
            written: (!reported.is_empty()).then(|| reported.into()),
        }
    }
}

impl Credential {
    /// Whether a caller that sends `self` for a scheme sends what `asked` calls
    /// for, when the two are one scheme.
    fn meets(&self, asked: &Credential) -> Acceptance {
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

/// A scheme that only one of the documents declares, and that the other one
/// has under another name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rename<'a> {
    /// The other document's name for it.
    To(&'a str),
    /// One of several names, there or here; those that may be one scheme share
    /// the number.
    Unclear(usize),
}

type Renames<'a> = HashMap<&'a str, Rename<'a>>;

/// The schemes that were renamed, by their name in the old and in the new
/// document. Two names are one scheme only when nothing else explains them:
/// each document declares its name and not the other one, the definitions are
/// complete and the same, and no third scheme fits. With several to choose
/// from, no choice is made.
fn renames<'a>(
    old: &HashMap<&'a str, Arc<Scheme>>,
    new: &HashMap<&'a str, Arc<Scheme>>,
) -> [Renames<'a>; 2] {
    type Definition<'s> = (&'s [Credential], Option<&'s str>);
    let mut candidates: HashMap<Definition<'_>, [Vec<&'a str>; 2]> = HashMap::new();
    for (side, (here, there)) in [(old, new), (new, old)].into_iter().enumerate() {
        for (name, scheme) in here {
            if !there.contains_key(name) && scheme.is_complete() {
                let definition = (&scheme.credentials[..], scheme.bearer_format.as_deref());
                candidates.entry(definition).or_default()[side].push(name);
            }
        }
    }
    let mut renames = [Renames::new(), Renames::new()];
    for (number, names) in candidates.values().enumerate() {
        match names {
            [old, new] if old.len() == 1 && new.len() == 1 => {
                renames[0].insert(old[0], Rename::To(new[0]));
                renames[1].insert(new[0], Rename::To(old[0]));
            }
            _ => {
                for (renames, names) in renames.iter_mut().zip(names) {
                    renames.extend(names.iter().map(|&name| (name, Rename::Unclear(number))));
                }
            }
        }
    }
    renames
}

/// A name that a requirement uses.
#[derive(Debug, Clone, Copy)]
struct Name<'a> {
    text: &'a str,
    rename: Option<Rename<'a>>,
}

impl Name<'_> {
    /// Whether this scheme is the one that the other document calls `other`.
    fn is(self, other: Name<'_>) -> Acceptance {
        match (self.rename, other.rename) {
            _ if self.text == other.text => Acceptance::Accepted,
            (Some(Rename::To(name)), _) if name == other.text => Acceptance::Accepted,
            (Some(Rename::Unclear(a)), Some(Rename::Unclear(b))) if a == b => Acceptance::Unclear,
            _ => Acceptance::Refused,
        }
    }
}

/// What a caller sends for one scheme of an alternative.
#[derive(Debug, Clone, Copy)]
struct Sent<'a> {
    name: Name<'a>,
    credential: &'a Credential,
    /// Sorted, without duplicates.
    scopes: &'a [String],
}

/// One scheme of an alternative, which any one of its credentials satisfies.
#[derive(Debug)]
struct Need<'a> {
    name: Name<'a>,
    credentials: &'a [Credential],
    /// Sorted, without duplicates.
    scopes: &'a [String],
}

impl Need<'_> {
    fn met_by(&self, sent: &Sent<'_>) -> Acceptance {
        let same_scheme = sent.name.is(self.name);
        if same_scheme == Acceptance::Refused
            || !self
                .scopes
                .iter()
                .all(|scope| sent.scopes.binary_search(scope).is_ok())
        {
            return Acceptance::Refused;
        }
        let credential = best(self.credentials, |asked| sent.credential.meets(asked));
        credential.min(same_scheme)
    }
}

/// The best answer any of `items` gets, refused without one.
fn best<T>(items: &[T], answer: impl Fn(&T) -> Acceptance) -> Acceptance {
    let mut best = Acceptance::Refused;
    for item in items {
        best = best.max(answer(item));
        if best == Acceptance::Accepted {
            break;
        }
    }
    best
}

/// The worst answer any of `items` gets, accepted without one.
fn worst<T>(items: &[T], answer: impl Fn(&T) -> Acceptance) -> Acceptance {
    let mut worst = Acceptance::Accepted;
    for item in items {
        worst = worst.min(answer(item));
        if worst == Acceptance::Refused {
            break;
        }
    }
    worst
}

/// How `callers` fare with the alternatives `asked`: the worst off of them,
/// each by the alternative that suits it best, for which it has to send
/// everything.
fn fare(callers: &[Vec<Sent<'_>>], asked: &[Vec<Need<'_>>]) -> Acceptance {
    worst(callers, |sent| {
        best(asked, |alternative| {
            worst(alternative, |need| best(sent, |sent| need.met_by(sent)))
        })
    })
}

/// `written` in the one form equal requirements share: scopes and alternatives
/// sorted, without duplicates and without an alternative that asks for more
/// than another one does. Empty when a caller may send nothing.
fn normalized(written: &[SecurityRequirement]) -> Arc<[SecurityRequirement]> {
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
    if alternatives
        .iter()
        .any(|alternative| alternative.is_empty())
    {
        return Arc::new([]);
    }
    let size: usize = alternatives.iter().map(size_of).sum();
    if size > REQUIREMENT_LIMIT {
        return alternatives.into_iter().collect();
    }
    let asks_less = |less: &SecurityRequirement, more: &SecurityRequirement| {
        less.len() <= more.len()
            && less.iter().all(|(name, scopes)| {
                more.iter().any(|(other, all)| {
                    name == other && scopes.iter().all(|scope| all.binary_search(scope).is_ok())
                })
            })
            && less != more
    };
    alternatives
        .iter()
        .filter(|more| !alternatives.iter().any(|less| asks_less(less, more)))
        .cloned()
        .collect()
}

/// Schemes plus scopes of an alternative.
fn size_of(alternative: &SecurityRequirement) -> usize {
    alternative.iter().map(|(_, scopes)| 1 + scopes.len()).sum()
}

/// One document's schemes and its own requirement.
struct Side<'a> {
    schemes: HashMap<&'a str, Arc<Scheme>>,
    renames: Renames<'a>,
    /// Stands for every name the document does not declare.
    undeclared: Arc<Scheme>,
    /// The document's `security`, normalized.
    inherited: Arc<[SecurityRequirement]>,
}

impl<'a> Side<'a> {
    fn new(doc: &'a ApiDocumentation) -> Self {
        // References to one scheme share its definition.
        let mut read: HashMap<*const Value, Arc<Scheme>> = HashMap::new();
        Side {
            schemes: doc
                .security_definitions
                .iter()
                .map(|(name, written)| {
                    let scheme = read
                        .entry(Arc::as_ptr(written))
                        .or_insert_with(|| Arc::new(Scheme::read(written)));
                    (name.as_str(), scheme.clone())
                })
                .collect(),
            renames: Renames::new(),
            undeclared: Arc::new(Scheme::undeclared()),
            inherited: normalized(doc.security.as_deref().unwrap_or_default()),
        }
    }

    fn scheme(&self, name: &str) -> &Scheme {
        self.schemes.get(name).unwrap_or(&self.undeclared)
    }

    /// The alternatives of a normalized requirement.
    fn needs<'r>(&'r self, requirement: &'r [SecurityRequirement]) -> Vec<Vec<Need<'r>>> {
        requirement
            .iter()
            .map(|alternative| {
                alternative
                    .iter()
                    .map(|(name, scopes)| Need {
                        name: Name {
                            text: name,
                            rename: self.renames.get(name.as_str()).copied(),
                        },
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

/// The old and the new `security` of an operation, `None` where it inherits.
type Written<'a> = [Option<&'a [SecurityRequirement]>; 2];

/// The security schemes and requirements of both documents, read once for the
/// whole diff.
pub(super) struct Security<'a> {
    old: Side<'a>,
    new: Side<'a>,
    /// Whether every scheme asks for the same in both documents.
    same_schemes: bool,
    /// The changes found, by what the operation declares.
    compared: RefCell<HashMap<Written<'a>, Option<Arc<SecurityChange>>>>,
}

impl<'a> Security<'a> {
    pub(super) fn new(old: &'a ApiDocumentation, new: &'a ApiDocumentation) -> Self {
        let (mut old, mut new) = (Side::new(old), Side::new(new));
        [old.renames, new.renames] = renames(&old.schemes, &new.schemes);
        Security {
            same_schemes: old.schemes.len() == new.schemes.len()
                && old.schemes.iter().all(|(name, scheme)| {
                    new.schemes
                        .get(name)
                        .is_some_and(|other| scheme.credentials == other.credentials)
                }),
            old,
            new,
            compared: RefCell::default(),
        }
    }

    /// Appends the operation's security change, if there is one.
    pub(super) fn diff_endpoint(
        &self,
        endpoint: &EndpointRef,
        old: &'a Endpoint,
        new: &'a Endpoint,
        changes: &mut Vec<Change>,
    ) {
        let written = [old.security.as_deref(), new.security.as_deref()];
        if self.same_schemes && written[0].is_some() && written[0] == written[1] {
            return;
        }
        let change = self
            .compared
            .borrow_mut()
            .entry(written)
            .or_insert_with(|| {
                let own = |side: usize, inherited: &Arc<[SecurityRequirement]>| {
                    written[side].map_or_else(|| inherited.clone(), normalized)
                };
                self.compare(own(0, &self.old.inherited), own(1, &self.new.inherited))
                    .map(Arc::new)
            })
            .clone();
        changes.extend(change.map(|change| Change {
            endpoint: endpoint.clone(),
            kind: ChangeKind::SecurityChanged {
                change,
                inherited: new.surface == OperationSurface::Webhook && written.contains(&None),
            },
        }));
    }

    /// The change between two normalized requirements, `None` when callers of
    /// each meet the other.
    fn compare(
        &self,
        old: Arc<[SecurityRequirement]>,
        new: Arc<[SecurityRequirement]>,
    ) -> Option<SecurityChange> {
        let schemes = self.schemes(&old, &new);
        // Holds past the limit too, where nothing else is compared.
        if old == new && schemes.iter().all(|scheme| !scheme.changed) {
            return None;
        }
        let mut limited = false;
        let (old_callers, new_callers) = match (old.is_empty(), new.is_empty()) {
            (_, true) => (Acceptance::Accepted, Acceptance::Refused),
            (true, _) => (Acceptance::Refused, Acceptance::Accepted),
            _ => {
                let (old, new) = (self.old.needs(&old), self.new.needs(&new));
                match (Side::callers(&old), Side::callers(&new)) {
                    (Some(old_callers), Some(new_callers)) => {
                        (fare(&old_callers, &new), fare(&new_callers, &old))
                    }
                    _ => {
                        limited = true;
                        (Acceptance::Refused, Acceptance::Refused)
                    }
                }
            }
        };
        if (old_callers, new_callers) == (Acceptance::Accepted, Acceptance::Accepted) {
            return None;
        }
        Some(SecurityChange {
            details: security_details(&old, &new, &schemes),
            old,
            new,
            schemes,
            old_callers,
            new_callers,
            limited,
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
                .flat_map(|alternative| alternative.iter().map(|(name, _)| name.as_str()))
                .collect()
        }
        fn unclear(names: &BTreeSet<&str>, renames: &Renames<'_>) -> BTreeSet<usize> {
            names
                .iter()
                .filter_map(|name| match renames.get(name) {
                    Some(&Rename::Unclear(number)) => Some(number),
                    _ => None,
                })
                .collect()
        }
        let (old, new) = (names(old), names(new));
        let unclear = [
            unclear(&old, &self.old.renames),
            unclear(&new, &self.new.renames),
        ];
        let rename = |used: bool, side: &Side<'a>, name: &str| {
            side.renames.get(name).copied().filter(|_| used)
        };
        old.union(&new)
            .map(|&name| {
                let before = old.contains(name).then(|| self.old.scheme(name));
                let after = new.contains(name).then(|| self.new.scheme(name));
                let was = rename(before.is_some(), &self.old, name);
                let is = rename(after.is_some(), &self.new, name);
                SecuritySchemeUse {
                    name: name.to_string(),
                    changed: before
                        .zip(after)
                        .is_some_and(|(before, after)| before.credentials != after.credentials),
                    old: before.map(|scheme| scheme.definition.clone()),
                    new: after.map(|scheme| scheme.definition.clone()),
                    renamed_from: match is {
                        Some(Rename::To(from)) if old.contains(from) => Some(from.to_string()),
                        _ => None,
                    },
                    perhaps_renamed: [was, is].into_iter().flatten().any(|rename| match rename {
                        Rename::Unclear(number) => {
                            unclear.iter().all(|numbers| numbers.contains(&number))
                        }
                        Rename::To(_) => false,
                    }),
                }
            })
            .collect()
    }
}
