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
//! every operation reads a rename the same way. Two names are one scheme for
//! certain only when neither document knows both of them, not even from a
//! requirement, and their whole definitions are the same, `description` and
//! `x-*` fields included: often nothing else says whose key it is.
//!
//! For one scheme, the definition says what a caller sends: each is read
//! through the document's `components.securitySchemes` or
//! `securityDefinitions` into the [`Credential`]s that satisfy it. One behind a
//! `$ref` that cannot be followed is not known, which the report warns of
//! ([`UnresolvedSecurityScheme`]). An OAuth 2.0
//! scheme is satisfied through any of its flows, so it stands for one
//! alternative per flow. Of a scheme that keeps its name, `description`,
//! `bearerFormat`, `x-*` and other fields and the list of scopes a flow offers
//! are not compared.
//!
//! # Comparison
//!
//! [`fare`] says how the callers of one requirement get on with the other:
//! each alternative they may rely on has to meet some alternative of the other
//! side, which it does when everything asked for there is among what they
//! send. Where only possible renames make it so, no scheme that they hold can
//! stand for two that are asked for ([`Assignment`]).
//! `formal/VimanamProofs/Security.lean` models it and proves that
//! [`Acceptance::Accepted`] leaves no caller behind.
//!
//! # Size
//!
//! A document of 100 KB can hold a requirement of 5,000 alternatives and 3,000
//! operations that inherit it, each compared with a requirement of its own. So
//! what takes the whole of a requirement is done once per requirement
//! ([`EffectiveRequirement`], [`Reading`]). What is done per change starts from
//! the smaller side, or stops after as many entries as a report shows.
//! Operations with the same pair of requirements share one [`SecurityChange`],
//! equal definitions one [`Scheme`], and what a record repeats is bounded
//! ([`details`]).

mod details;
mod requirement;
mod scheme;
mod text;
mod unresolved;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::models::{ApiDocumentation, Endpoint, OperationSurface, SecurityRequirement};

use super::{Change, ChangeKind, EndpointRef};
use details::work;
pub use requirement::EffectiveRequirement;
use scheme::{Credential, DefinitionChange, OtherFields, Scheme, other_fields};
use text::Few;
pub(crate) use text::describe_security_change;
pub use unresolved::UnresolvedSecurityScheme;

/// How the callers that met one side's security requirement fare with the
/// other side's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Acceptance {
    /// Some caller sends nothing the other side accepts.
    Refused,
    /// The documents do not say whether a credential that callers already have
    /// is still good: it now comes from another URL, a scheme is not (fully)
    /// defined, or a scheme may have been renamed, or not.
    Unclear,
    /// Every caller sends what the other side asks for.
    Accepted,
}

/// A changed security requirement.
#[derive(Debug, Clone, PartialEq)]
pub struct SecurityChange {
    /// The old effective requirement.
    pub old: Arc<EffectiveRequirement>,
    /// The new effective requirement.
    pub new: Arc<EffectiveRequirement>,
    /// How callers of the old requirement fare with the new one.
    pub old_callers: Acceptance,
    /// How callers of the new requirement fare with the old one, which is what
    /// counts for a webhook: there the API provider is the caller.
    pub new_callers: Acceptance,
    /// Whether a side was too large to compare, so that the change counts as
    /// refused both ways.
    pub limited: bool,
    /// What a report says of the schemes.
    notes: Notes,
    /// What a JSON record says of them.
    schemes: Value,
}

impl SecurityChange {
    /// What a JSON record says of the change but `limited`.
    pub(super) fn details(&self) -> Map<String, Value> {
        [
            ("before", &self.old.json),
            ("after", &self.new.json),
            ("schemes", &self.schemes),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.clone()))
        .collect()
    }

    /// A change with nothing but what its severity depends on.
    #[cfg(test)]
    pub(super) fn rated(old_callers: Acceptance, new_callers: Acceptance) -> Arc<Self> {
        let none = Arc::new(EffectiveRequirement::new(&[]));
        Arc::new(SecurityChange {
            old: none.clone(),
            new: none,
            old_callers,
            new_callers,
            limited: false,
            notes: Notes::default(),
            schemes: json!([]),
        })
    }
}

/// The schemes of a change that the two requirements alone do not explain, the
/// first few of each kind. Names are the numbers that
/// [`EffectiveRequirement::name`] has for them.
#[derive(Debug, Clone, Default, PartialEq)]
struct Notes {
    /// The old and the new name.
    renamed: Few<(usize, usize)>,
    perhaps_renamed: Few<PossibleRename>,
    /// Schemes of both requirements that ask for something else now, by the
    /// number of the old name.
    redefined: Few<(usize, Arc<DefinitionChange>)>,
}

/// Old and new names of which some may be one scheme.
#[derive(Debug, Clone, PartialEq)]
struct PossibleRename {
    names: [Few<usize>; 2],
    in_use: [bool; 2],
    other_fields: Option<Arc<OtherFields>>,
}

/// Most schemes plus scopes compared on one side of an operation, after every
/// OAuth 2.0 scheme is written out per flow. The combinations grow
/// exponentially and comparing is quadratic; past the limit a change is
/// reported as refused in both directions, which is Breaking.
pub(super) const REQUIREMENT_LIMIT: usize = 512;

/// A scheme that only one of the documents declares, and that the other one
/// has, or may have, under another name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rename<'a> {
    /// The other document's name for it.
    To(&'a str),
    /// The number of its [`Group`].
    Unclear(usize),
}

/// The schemes with one compared definition that only one of the documents
/// declares, where that leaves open which is which.
#[derive(Debug)]
struct Group {
    /// For one scheme on either side: whether a requirement of the other
    /// document uses its name too.
    in_use: [bool; 2],
    /// For one scheme on either side: what else differs in their definitions.
    other_fields: Option<Arc<OtherFields>>,
}

type Renames<'a> = HashMap<&'a str, Rename<'a>>;

/// The schemes that were renamed, by their name in the old and in the new
/// document, and the groups of those that may have been. Two names are one
/// scheme only when nothing else explains them: each document declares its name
/// and neither declares the other one nor uses it in a requirement, the
/// definitions are complete and the same in every field, and no third scheme
/// fits by what is compared. With several to choose
/// from, no choice is made, not even when one of them has the same description.
fn renames<'a>(old: &Side<'a>, new: &Side<'a>) -> ([Renames<'a>; 2], Vec<Group>) {
    type Definition<'s> = (&'s [Credential], Option<&'s str>);
    let mut candidates: HashMap<Definition<'_>, [Vec<&'a str>; 2]> = HashMap::new();
    for (side, (here, there)) in [(old, new), (new, old)].into_iter().enumerate() {
        for (name, scheme) in &here.schemes {
            if !there.schemes.contains_key(name) && scheme.is_complete() {
                let definition = (&scheme.credentials[..], scheme.bearer_format.as_deref());
                candidates.entry(definition).or_default()[side].push(name);
            }
        }
    }
    let mut renames = [Renames::new(), Renames::new()];
    let mut groups = Vec::new();
    for names in candidates.values() {
        let group = match &names.each_ref().map(|names| &names[..]) {
            [[], _] | [_, []] => continue,
            [[from], [to]] => {
                let other_fields = other_fields(
                    &old.doc.security_definitions[*from],
                    &new.doc.security_definitions[*to],
                );
                let in_use = [new.uses(from), old.uses(to)];
                if other_fields.is_none() && in_use == [false, false] {
                    renames[0].insert(from, Rename::To(to));
                    renames[1].insert(to, Rename::To(from));
                    continue;
                }
                Group {
                    in_use,
                    other_fields: other_fields.map(Arc::new),
                }
            }
            _ => Group {
                in_use: [false, false],
                other_fields: None,
            },
        };
        for (renames, names) in renames.iter_mut().zip(names) {
            renames.extend(
                names
                    .iter()
                    .map(|&name| (name, Rename::Unclear(groups.len()))),
            );
        }
        groups.push(group);
    }
    (renames, groups)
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
        work(1);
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
    let mut assignment = Assignment::default();
    let mut worst_off = Acceptance::Accepted;
    for sent in callers {
        let mut found = Acceptance::Refused;
        for alternative in asked {
            let answer = worst(alternative, |need| best(sent, |sent| need.met_by(sent)));
            // Accepted needs no assignment: a scheme that certainly is another
            // one is no third one.
            if answer > found
                && (answer == Acceptance::Accepted || assignment.exists(sent, alternative))
            {
                found = answer;
                if found >= worst_off {
                    break;
                }
            }
        }
        worst_off = worst_off.min(found);
        if worst_off == Acceptance::Refused {
            break;
        }
    }
    worst_off
}

/// Finds a scheme for each one that is asked for, among those that a caller
/// sends and that may meet it, and none for two. A scheme is renamed to one
/// other at most, so a caller with one token has none for two schemes that both
/// may be its new name.
///
/// This is a bipartite matching, found by augmenting paths. Either side has at
/// most [`REQUIREMENT_LIMIT`] schemes. The lists are kept from one search to
/// the next only to allocate them once.
#[derive(Default)]
struct Assignment {
    sent: usize,
    /// For each need, whether each scheme sent may meet it.
    meets: Vec<bool>,
    /// The need that each scheme sent is for.
    taken_by: Vec<Option<usize>>,
    /// The schemes that were tried for one need.
    tried: Vec<bool>,
}

impl Assignment {
    fn exists(&mut self, sent: &[Sent<'_>], needs: &[Need<'_>]) -> bool {
        if needs.len() > sent.len() {
            return false;
        }
        self.sent = sent.len();
        self.meets.clear();
        for need in needs {
            let meets = sent.iter().map(|sent| need.met_by(sent));
            self.meets
                .extend(meets.map(|answer| answer != Acceptance::Refused));
        }
        self.taken_by.clear();
        self.taken_by.resize(sent.len(), None);
        (0..needs.len()).all(|need| {
            self.tried.clear();
            self.tried.resize(self.sent, false);
            self.find(need)
        })
    }

    /// Finds a scheme for `need`, giving others another one if that frees one.
    fn find(&mut self, need: usize) -> bool {
        let row = need * self.sent;
        work(self.sent);
        let free = (0..self.sent).find(|at| self.meets[row + at] && self.taken_by[*at].is_none());
        if let Some(at) = free {
            self.taken_by[at] = Some(need);
            return true;
        }
        for at in 0..self.sent {
            if !self.meets[row + at] || std::mem::replace(&mut self.tried[at], true) {
                continue;
            }
            if self.taken_by[at].is_none_or(|other| self.find(other)) {
                self.taken_by[at] = Some(need);
                return true;
            }
        }
        false
    }
}

/// One document's schemes and its own requirement.
struct Side<'a> {
    doc: &'a ApiDocumentation,
    schemes: HashMap<&'a str, Arc<Scheme>>,
    renames: Renames<'a>,
    /// Stands for every name the document does not declare.
    undeclared: Scheme,
    /// The document's `security`.
    inherited: Arc<EffectiveRequirement>,
    /// Every name that a requirement of the document uses, when it is asked
    /// for.
    used: OnceCell<HashSet<&'a str>>,
    /// Whether any scheme is behind a `$ref` that cannot be followed.
    unresolved: bool,
}

impl<'a> Side<'a> {
    fn new(doc: &'a ApiDocumentation) -> Self {
        // References to one scheme share its definition.
        let mut read: HashMap<*const Value, Arc<Scheme>> = HashMap::new();
        Side {
            doc,
            schemes: doc
                .security_definitions
                .iter()
                .map(|(name, written)| {
                    let scheme = read
                        .entry(Arc::as_ptr(&written.definition))
                        .or_insert_with(|| Arc::new(Scheme::read(&written.definition)));
                    (name.as_str(), scheme.clone())
                })
                .collect(),
            renames: Renames::new(),
            undeclared: Scheme::undeclared(),
            inherited: Arc::new(EffectiveRequirement::new(
                doc.security.as_deref().unwrap_or_default(),
            )),
            used: OnceCell::new(),
            unresolved: doc
                .security_definitions
                .values()
                .any(|definition| definition.unresolved.is_some()),
        }
    }

    /// Whether any requirement of the document uses `name`.
    fn uses(&self, name: &str) -> bool {
        let used = self.used.get_or_init(|| {
            let own = self.doc.endpoints.iter().map(|it| &it.security);
            own.chain([&self.doc.security])
                .flatten()
                .flat_map(|requirement| names_of(requirement))
                .collect()
        });
        used.contains(name)
    }

    fn scheme(&self, name: &str) -> &Scheme {
        self.schemes.get(name).map_or(&self.undeclared, |it| it)
    }
}

/// The schemes that `security` names, as often as it does.
fn names_of(security: &[SecurityRequirement]) -> impl Iterator<Item = &str> {
    let schemes = security.iter().flat_map(|alternative| alternative.iter());
    schemes.map(|(name, _)| name.as_str())
}

/// A scheme that a requirement uses, as its document has it.
#[derive(Clone, Copy)]
struct Use<'r> {
    scheme: &'r Scheme,
    rename: Option<Rename<'r>>,
}

/// A requirement in its document.
struct Reading<'r> {
    requirement: &'r Arc<EffectiveRequirement>,
    /// Every scheme that it uses, by the number of its name.
    uses: Vec<Use<'r>>,
    /// The numbers of the names in each [`Group`].
    groups: BTreeMap<usize, Vec<usize>>,
    /// The alternatives, and what each caller of the requirement may send: one
    /// entry per alternative and choice of OAuth 2.0 flows. `None` past
    /// [`REQUIREMENT_LIMIT`].
    compared: Option<Alternatives<'r>>,
    digest: OnceCell<String>,
}

struct Alternatives<'r> {
    needs: Vec<Vec<Need<'r>>>,
    callers: Vec<Vec<Sent<'r>>>,
}

impl<'r> Reading<'r> {
    fn new(requirement: &'r Arc<EffectiveRequirement>, side: &'r Side<'_>) -> Self {
        let uses: Vec<Use<'r>> = (0..requirement.names.len())
            .map(|index| {
                let name = requirement.name(index);
                Use {
                    scheme: side.scheme(name),
                    rename: side.renames.get(name).copied(),
                }
            })
            .collect();
        work(uses.len());
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (index, scheme) in uses.iter().enumerate() {
            if let Some(Rename::Unclear(group)) = scheme.rename {
                groups.entry(group).or_default().push(index);
            }
        }
        Reading {
            compared: Alternatives::new(requirement, side),
            requirement,
            uses,
            groups,
            digest: OnceCell::new(),
        }
    }

    /// The SHA-256 of the names, the definitions and what the document says of
    /// renames.
    fn digest(&self) -> &str {
        self.digest.get_or_init(|| {
            let uses = self.uses.iter().zip(&self.requirement.json_names);
            let uses = uses.map(|(scheme, name)| {
                let rename = match scheme.rename {
                    None => "",
                    Some(Rename::To(_)) => "renamed",
                    Some(Rename::Unclear(_)) => "perhaps_renamed",
                };
                json!([name, scheme.scheme.json_digest, rename])
            });
            details::digest(&uses.collect())
        })
    }
}

impl<'r> Alternatives<'r> {
    fn new(requirement: &'r EffectiveRequirement, side: &'r Side<'_>) -> Option<Self> {
        let mut size = 0usize;
        for alternative in requirement.iter() {
            let mut choices = 1usize;
            let mut written = 0usize;
            for (name, scopes) in alternative.iter() {
                work(1);
                choices = choices.checked_mul(side.scheme(name).credentials.len())?;
                written += 1 + scopes.len();
            }
            size = choices
                .checked_mul(written)
                .and_then(|more| size.checked_add(more))
                .filter(|&size| size <= REQUIREMENT_LIMIT)?;
        }
        let needs: Vec<Vec<Need<'r>>> = requirement
            .iter()
            .map(|alternative| {
                alternative
                    .iter()
                    .map(|(name, scopes)| Need {
                        name: Name {
                            text: name,
                            rename: side.renames.get(name.as_str()).copied(),
                        },
                        credentials: &side.scheme(name).credentials,
                        scopes,
                    })
                    .collect()
            })
            .collect();
        let mut callers = Vec::new();
        for needs in &needs {
            let choices: usize = needs.iter().map(|need| need.credentials.len()).product();
            // Every choice of one credential for each scheme, as the digits of
            // a number.
            callers.extend((0..choices).map(|mut choice| {
                let sent = needs.iter().map(|need| {
                    let credential = &need.credentials[choice % need.credentials.len()];
                    choice /= need.credentials.len();
                    Sent {
                        name: need.name,
                        credential,
                        scopes: need.scopes,
                    }
                });
                sent.collect::<Vec<_>>()
            }));
        }
        Some(Alternatives { needs, callers })
    }
}

/// The security schemes and requirements of both documents, read once for the
/// whole diff.
pub(super) struct Sides<'a> {
    old: Side<'a>,
    new: Side<'a>,
    groups: Vec<Group>,
    /// How the schemes that do not ask for the same in both documents changed,
    /// by name.
    redefined: HashMap<&'a str, Arc<DefinitionChange>>,
}

impl<'a> Sides<'a> {
    pub(super) fn new(old: &'a ApiDocumentation, new: &'a ApiDocumentation) -> Self {
        let (mut old, mut new) = (Side::new(old), Side::new(new));
        let (renames, groups) = renames(&old, &new);
        [old.renames, new.renames] = renames;
        let mut redefined = HashMap::new();
        // References to one scheme share how its definition changed.
        let mut changed: HashMap<[*const Scheme; 2], Arc<DefinitionChange>> = HashMap::new();
        for &name in old.schemes.keys().chain(new.schemes.keys()) {
            let (before, after) = (old.scheme(name), new.scheme(name));
            if before.credentials != after.credentials {
                let change = changed
                    .entry([before, after].map(std::ptr::from_ref))
                    .or_insert_with(|| Arc::new(DefinitionChange::new(before, after)));
                redefined.insert(name, change.clone());
            }
        }
        Sides {
            old,
            new,
            groups,
            redefined,
        }
    }
}

/// The old and the new `security` of an operation, `None` where it inherits.
type Written<'a> = [Option<&'a [SecurityRequirement]>; 2];

/// Compares the operations of both documents.
pub(super) struct Security<'a> {
    sides: &'a Sides<'a>,
    /// The documents' own requirements.
    inherited: [Reading<'a>; 2],
    /// The changes found, by what the operation declares.
    compared: RefCell<HashMap<Written<'a>, Option<Arc<SecurityChange>>>>,
    /// Of both documents: the schemes in a compared requirement that are behind
    /// a `$ref` that cannot be followed, and whether an operation inherits the
    /// document's requirement.
    unresolved: [RefCell<HashSet<&'a str>>; 2],
    inherits: [Cell<bool>; 2],
}

impl<'a> Security<'a> {
    pub(super) fn new(sides: &'a Sides<'a>) -> Self {
        Security {
            sides,
            inherited: [&sides.old, &sides.new].map(|side| Reading::new(&side.inherited, side)),
            compared: RefCell::default(),
            unresolved: Default::default(),
            inherits: Default::default(),
        }
    }

    /// Notes which schemes of a compared requirement cannot be followed.
    fn note_unresolved(&self, side: usize, written: Option<&'a [SecurityRequirement]>) {
        let doc = [&self.sides.old, &self.sides.new][side];
        if !doc.unresolved {
            return;
        }
        let Some(own) = written else {
            if !self.inherits[side].replace(true) {
                self.note_unresolved(side, Some(doc.doc.security.as_deref().unwrap_or_default()));
            }
            return;
        };
        let definitions = &doc.doc.security_definitions;
        let unresolved = names_of(own).filter(|name| {
            let definition = definitions.get(*name);
            definition.is_some_and(|it| it.unresolved.is_some())
        });
        self.unresolved[side].borrow_mut().extend(unresolved);
    }

    /// The schemes that a compared requirement uses and that cannot be
    /// followed, the old document's first, each in document order.
    pub(super) fn unresolved(&self) -> Vec<UnresolvedSecurityScheme> {
        let mut found = Vec::new();
        for (side, doc) in [&self.sides.old, &self.sides.new].into_iter().enumerate() {
            let names = self.unresolved[side].borrow();
            for (name, definition) in &doc.doc.security_definitions {
                if let Some(reference) = &definition.unresolved
                    && names.contains(name.as_str())
                {
                    found.push(UnresolvedSecurityScheme {
                        old: side == 0,
                        pointer: definition.pointer.clone(),
                        reference: reference.clone(),
                    });
                }
            }
        }
        found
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
        for (side, written) in written.into_iter().enumerate() {
            self.note_unresolved(side, written);
        }
        if self.sides.redefined.is_empty() && written[0].is_some() && written[0] == written[1] {
            return;
        }
        let change = self
            .compared
            .borrow_mut()
            .entry(written)
            .or_insert_with(|| {
                let own =
                    written.map(|own| own.map(|own| Arc::new(EffectiveRequirement::new(own))));
                let [old, new] = [(&own[0], &self.sides.old), (&own[1], &self.sides.new)]
                    .map(|(own, side)| own.as_ref().map(|own| Reading::new(own, side)));
                let old = old.as_ref().unwrap_or(&self.inherited[0]);
                let new = new.as_ref().unwrap_or(&self.inherited[1]);
                self.compare(old, new).map(Arc::new)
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

    /// The change between two requirements, `None` when callers of each meet
    /// the other.
    fn compare(&self, old: &Reading<'_>, new: &Reading<'_>) -> Option<SecurityChange> {
        // From the side with fewer names; the numbers are of the old name and
        // the new one.
        let swap = new.uses.len() < old.uses.len();
        let (few, many) = if swap { (new, old) } else { (old, new) };
        work(few.uses.len());
        let ordered = |here: usize, there: usize| if swap { (there, here) } else { (here, there) };
        let shared: Vec<(usize, usize)> = (0..few.uses.len())
            .filter_map(|index| {
                let there = many.requirement.find(few.requirement.name(index))?;
                Some(ordered(index, there))
            })
            .collect();
        let redefined: Vec<(usize, &Arc<DefinitionChange>)> = shared
            .iter()
            .filter_map(|&(at, _)| Some((at, self.sides.redefined.get(old.requirement.name(at))?)))
            .collect();
        // Holds past the limit too, where nothing else is compared.
        if redefined.is_empty() && old.requirement == new.requirement {
            return None;
        }
        let mut limited = false;
        let empty = (old.requirement.is_empty(), new.requirement.is_empty());
        let (old_callers, new_callers) = match (empty, &old.compared, &new.compared) {
            ((_, true), ..) => (Acceptance::Accepted, Acceptance::Refused),
            ((true, _), ..) => (Acceptance::Refused, Acceptance::Accepted),
            (_, Some(old), Some(new)) => (
                fare(&old.callers, &new.needs),
                fare(&new.callers, &old.needs),
            ),
            _ => {
                limited = true;
                (Acceptance::Refused, Acceptance::Refused)
            }
        };
        if (old_callers, new_callers) == (Acceptance::Accepted, Acceptance::Accepted) {
            return None;
        }

        let mut renamed: Vec<(usize, usize)> = (0..few.uses.len())
            .filter_map(|index| match few.uses[index].rename {
                Some(Rename::To(name)) => Some(ordered(index, many.requirement.find(name)?)),
                _ => None,
            })
            .collect();
        renamed.sort_by_key(|&(_, to)| to);
        let mut groups: Vec<(usize, &Group)> = few
            .groups
            .keys()
            .filter(|group| many.groups.contains_key(group))
            .map(|&group| (group, &self.sides.groups[group]))
            .collect();
        // The numbers of the groups are not the same on every run.
        groups.sort_by_key(|(group, _)| old.groups[group][0]);
        Some(SecurityChange {
            schemes: details::schemes(old, new, shared.len(), &renamed, &groups),
            notes: Notes {
                perhaps_renamed: Few::of(
                    groups.len(),
                    groups.iter().map(|(number, group)| PossibleRename {
                        names: [old, new].map(|side| {
                            let names = &side.groups[number];
                            Few::of(names.len(), names.iter().copied())
                        }),
                        in_use: group.in_use,
                        other_fields: group.other_fields.clone(),
                    }),
                ),
                redefined: Few::of(
                    redefined.len(),
                    redefined.iter().map(|&(at, change)| (at, change.clone())),
                ),
                renamed: Few::of(renamed.len(), renamed),
            },
            old: old.requirement.clone(),
            new: new.requirement.clone(),
            old_callers,
            new_callers,
            limited,
        })
    }
}

#[cfg(all(test, feature = "openapi"))]
mod tests;
