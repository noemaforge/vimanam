//! One side's effective requirement in the form that equal requirements share,
//! with what the comparison and the reports look up in it.
//!
//! Thousands of operations can inherit one requirement of thousands of schemes
//! and each be compared with a small one of its own. So everything that takes
//! the whole of a requirement is done once, here, and what is done per change
//! starts from the smaller side or stops after a few entries.

use std::collections::BTreeSet;
use std::ops::Deref;

use serde_json::{Map, Value};

use super::REQUIREMENT_LIMIT;
use super::details::{MAX_REQUIREMENT_JSON, bounded, limited, work};
use super::text::shared_start;
use crate::models::SecurityRequirement;

/// What an operation requires of its caller: its own `security`, else the
/// document's, as a list of alternatives. Alternatives, schemes and scopes are
/// sorted, without duplicates or alternatives that ask for more than another
/// one. Empty when a caller may send nothing.
#[derive(Debug)]
pub struct EffectiveRequirement {
    alternatives: Vec<SecurityRequirement>,
    /// Every scheme name, once.
    pub(super) names: Texts,
    /// The same as JSON reports them.
    pub(super) json_names: Vec<String>,
    /// Every scope of any scheme, once.
    pub(super) scopes: Texts,
    /// The requirement as JSON reports it.
    pub(super) json: Value,
}

impl Deref for EffectiveRequirement {
    type Target = [SecurityRequirement];

    fn deref(&self) -> &Self::Target {
        &self.alternatives
    }
}

impl PartialEq for EffectiveRequirement {
    fn eq(&self, other: &Self) -> bool {
        self.alternatives == other.alternatives
    }
}

impl Eq for EffectiveRequirement {}

impl EffectiveRequirement {
    /// `written` in normal form.
    pub(super) fn new(written: &[SecurityRequirement]) -> Self {
        let alternatives = normalized(written);
        work(alternatives.iter().map(size_of).sum());
        let mut names = Vec::new();
        let mut scopes = Vec::new();
        for (a, alternative) in alternatives.iter().enumerate() {
            for (s, (_, all)) in alternative.iter().enumerate() {
                names.push(Place::new(a, s, None));
                scopes.extend((0..all.len()).map(|scope| Place::new(a, s, Some(scope))));
            }
        }
        let names = Texts::new(&alternatives, names);
        let json_names = names
            .places
            .iter()
            .map(|place| bounded(place.text(&alternatives)).into_owned())
            .collect();
        let json: Vec<Value> = alternatives
            .iter()
            .map(|alternative| {
                let schemes = alternative.iter().map(|(name, scopes)| {
                    let scopes: Vec<Value> =
                        scopes.iter().map(|scope| bounded(scope).into()).collect();
                    (bounded(name).into_owned(), scopes.into())
                });
                Value::Object(schemes.collect::<Map<_, _>>())
            })
            .collect();
        EffectiveRequirement {
            names,
            json_names,
            scopes: Texts::new(&alternatives, scopes),
            json: limited(json.into(), MAX_REQUIREMENT_JSON),
            alternatives,
        }
    }

    /// Scheme name number `index`, in order.
    pub(super) fn name(&self, index: usize) -> &str {
        self.names.places[index].text(&self.alternatives)
    }

    /// The number of scheme `name`, if any alternative uses it.
    pub(super) fn find(&self, name: &str) -> Option<usize> {
        self.names.find(&self.alternatives, name).ok()
    }

    pub(super) fn has_scope(&self, scope: &str) -> bool {
        self.scopes.find(&self.alternatives, scope).is_ok()
    }

    /// How many bytes `name` shares with the scheme name most like it.
    pub(super) fn like_name(&self, name: &str) -> usize {
        self.names.like(&self.alternatives, name)
    }

    /// How many bytes `scope` shares with the scope most like it.
    pub(super) fn like_scope(&self, scope: &str) -> usize {
        self.scopes.like(&self.alternatives, scope)
    }

    /// The alternative most like one that is not among them: it shares the most
    /// schemes from the start.
    pub(super) fn nearest(
        &self,
        alternative: &SecurityRequirement,
    ) -> Option<&SecurityRequirement> {
        let (Ok(at) | Err(at)) = self.alternatives.binary_search(alternative);
        let shared = |other: &&SecurityRequirement| {
            let pairs = || alternative.iter().zip(other.iter());
            let same = pairs().take_while(|(a, b)| a == b).count();
            let name = pairs().nth(same).is_some_and(|(a, b)| a.0 == b.0);
            (same, name)
        };
        let around = &self.alternatives[at.saturating_sub(1)..self.len().min(at + 1)];
        around.iter().max_by_key(shared)
    }
}

/// Where a requirement writes a text: the alternative, its scheme, and the
/// scope, if it is not the scheme's name.
#[derive(Debug, Clone, Copy)]
struct Place {
    alternative: u32,
    scheme: u32,
    scope: Option<u32>,
}

impl Place {
    fn new(alternative: usize, scheme: usize, scope: Option<usize>) -> Self {
        let small = |index: usize| u32::try_from(index).expect("a document has fewer entries");
        Place {
            alternative: small(alternative),
            scheme: small(scheme),
            scope: scope.map(small),
        }
    }

    fn text(self, alternatives: &[SecurityRequirement]) -> &str {
        let (name, scopes) = &alternatives[self.alternative as usize][self.scheme as usize];
        self.scope.map_or(name, |scope| &scopes[scope as usize])
    }
}

/// Different texts of a requirement, sorted.
#[derive(Debug)]
pub(super) struct Texts {
    places: Vec<Place>,
    /// How many bytes each shares with the other one most like it, which is
    /// next to it.
    shared: Vec<usize>,
}

impl Texts {
    fn new(alternatives: &[SecurityRequirement], mut places: Vec<Place>) -> Self {
        let text = |place: &Place| place.text(alternatives);
        places.sort_by(|a, b| text(a).cmp(text(b)));
        places.dedup_by(|a, b| text(a) == text(b));
        let mut shared = vec![0; places.len()];
        for index in 1..places.len() {
            let start = shared_start(text(&places[index - 1]), text(&places[index]));
            shared[index - 1] = start.max(shared[index - 1]);
            shared[index] = start;
        }
        Texts { places, shared }
    }

    pub(super) fn len(&self) -> usize {
        self.places.len()
    }

    fn find(&self, alternatives: &[SecurityRequirement], text: &str) -> Result<usize, usize> {
        self.places
            .binary_search_by(|place| place.text(alternatives).cmp(text))
    }

    fn like(&self, alternatives: &[SecurityRequirement], text: &str) -> usize {
        match self.find(alternatives, text) {
            Ok(index) => self.shared[index],
            Err(index) => self.places[index.saturating_sub(1)..self.len().min(index + 1)]
                .iter()
                .map(|place| shared_start(place.text(alternatives), text))
                .max()
                .unwrap_or(0),
        }
    }
}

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
    if alternatives
        .iter()
        .any(|alternative| alternative.is_empty())
    {
        return Vec::new();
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
