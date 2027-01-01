//! Compares `$ref` targets as edges: every schema use (a parameter, a request
//! body, a response) is compared locally with [`PairResolver::localize`], which
//! records each pair of component names that both sides reference at the same
//! position. Each `(old component, new component)` pair is then compared once,
//! the same way, and its changes are reported once per usage direction with
//! every use that reaches it (directly or through other changed or
//! retargeted components) listed beside them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexSet;
use serde_json::Value;

use super::align::UNIONS;
use super::bounds::{End, unreported};
use super::value::writes_null;
use super::{
    Change, ChangeKind, ComponentRef, Direction, FailClosed, RespelledRule, SchemaUse, ValueChange,
    ValueChangeKind, overlap_matters, siblings_matter, value_changes,
};
use crate::resolve::{
    ClosedRegions, DIFF_KEPT_LIMIT, DiffInlined, PairResolver, RefEdge, Regions, RootUnion, weight,
};
use crate::utils::canonicalize_schema_value;

/// Collects the local comparisons of one diff and, at the end, the changes of
/// the component pairs they reach.
pub(super) struct Components<'r, 'a> {
    resolver: &'r PairResolver<'a>,
    /// Uses that reference at least one pair worth comparing, in report order.
    uses: Vec<SchemaUse>,
    /// The pairs each entry of `uses` references directly.
    use_edges: Vec<Vec<RefEdge>>,
    /// The local comparison of each schema pair already compared, by the
    /// pair's exact JSON text (#196). A comparison is a function of the two
    /// values alone (the documents are fixed), and many uses compare the same
    /// pair: a request and its response bodies, each media type of one body
    /// (#154), and every endpoint that shares a body, so each pair is walked
    /// once however many uses repeat it.
    ///
    /// With each, the weight of its changes if it inlined something, else 0:
    /// every use holds a copy, so past the limit one is compared again, which
    /// then inlines nothing.
    compared: HashMap<(String, String), Rc<Compared>>,
    /// What the walks of this diff have inlined so far.
    inlined: DiffInlined,
}

impl<'r, 'a> Components<'r, 'a> {
    pub(super) fn new(resolver: &'r PairResolver<'a>) -> Self {
        Components {
            resolver,
            uses: Vec::new(),
            use_edges: Vec::new(),
            compared: HashMap::new(),
            inlined: DiffInlined::default(),
        }
    }

    pub(super) fn resolver(&self) -> &'r PairResolver<'a> {
        self.resolver
    }

    /// Drops edges that provably compare equal: a component paired with
    /// itself whose whole reference closure is unchanged.
    fn relevant(&self, edges: Vec<RefEdge>) -> Vec<RefEdge> {
        let mut seen = HashSet::new();
        edges
            .into_iter()
            .filter(
                |RefEdge {
                     names: (old, new), ..
                 }| old != new || !self.resolver.is_stable(old),
            )
            .filter(|edge| seen.insert(edge.clone()))
            .collect()
    }

    /// The local changes between two serialized schemas (`Null` when absent)
    /// of one use, with references compared as edges, each with why it fails
    /// closed if it does; records the edges.
    pub(super) fn compare(
        &mut self,
        use_: SchemaUse,
        old: &Value,
        new: &Value,
    ) -> Vec<(ValueChange, Option<FailClosed>)> {
        let key = (old.to_string(), new.to_string());
        let compared = match self.compared.get(&key) {
            Some(compared) if compared.2 == 0 || !self.inlined.is_spent() => {
                self.inlined.keep(compared.2);
                Rc::clone(compared)
            }
            _ => {
                let before = self.inlined.kept();
                let (changes, _, edges) = self.local_changes(old, new, false);
                let weight = self.inlined.kept() - before;
                let compared = Rc::new((changes, edges, weight));
                self.compared.insert(key, Rc::clone(&compared));
                compared
            }
        };
        let (changes, edges, _) = &*compared;
        if !edges.is_empty() {
            self.uses.push(use_);
            self.use_edges.push(edges.clone());
        }
        changes.clone()
    }

    /// The local changes between two schemas, each with why it fails closed
    /// (beneath a region the walk closed), and the relevant edges. With
    /// `overlaid`, also what a use sees through an overlay that voids a respelling
    /// rule at the root, when one applied ([`Plain`]).
    fn local_changes(
        &self,
        old_value: &Value,
        new_value: &Value,
        overlaid: bool,
    ) -> (Vec<Local>, Option<Plain>, Vec<RefEdge>) {
        let (mut edges, mut members, mut regions) = (Vec::new(), Vec::new(), Regions::default());
        let (inlined_before, was_spent) = (self.inlined.total(), self.inlined.is_spent());
        let mut root = RootUnion::Allowed;
        let (mut old, mut new) = self.resolver.localize_for_diff(
            old_value,
            new_value,
            &mut edges,
            &mut members,
            &mut regions,
            &self.inlined,
            &mut root,
        );
        canonicalize_schema_value(&mut old);
        canonicalize_schema_value(&mut new);
        let regions = Found::new(regions);
        let locals = |changes: Vec<ValueChange>| regions.mark(changes);
        let plain = if !overlaid {
            None
        } else if root == RootUnion::Collapsed {
            Some(self.uncollapsed(old_value, new_value, &mut edges))
        } else {
            let keywords = plain_keywords(&old, &new, &members, &regions);
            let unreported = match (&old, &new) {
                (Value::Object(old), Value::Object(new)) => unreported([old, new], old, new, ""),
                _ => Vec::new(),
            };
            (keywords.is_some() || !unreported.is_empty()).then(|| Plain {
                uncollapsed: None,
                keywords,
                unreported: unreported
                    .into_iter()
                    .map(|change| (change, None))
                    .collect(),
            })
        };
        let mut changes = value_changes(&old, &new);
        // Changes inside `required`/`enum` members that hold references.
        changes.extend(members);
        let changes = locals(changes);
        if self.inlined.total() > inlined_before {
            let weight = weight_of(changes.iter().map(|(change, _)| change));
            self.inlined.keep(weight);
            // More than a whole report may hold, from this comparison alone: it
            // is made again, now with nothing left to inline.
            if weight > DIFF_KEPT_LIMIT && !was_spent {
                drop((changes, plain, edges));
                return self.local_changes(old_value, new_value, overlaid);
            }
        }
        (changes, plain, self.relevant(edges))
    }

    /// [`Self::local_changes`] of a schema and a union, compared keyword by
    /// keyword.
    fn uncollapsed(&self, old: &Value, new: &Value, edges: &mut Vec<RefEdge>) -> Plain {
        let (mut members, mut regions) = (Vec::new(), Regions::default());
        let (mut old, mut new) = self.resolver.localize_for_diff(
            old,
            new,
            edges,
            &mut members,
            &mut regions,
            &self.inlined,
            &mut RootUnion::Refused,
        );
        canonicalize_schema_value(&mut old);
        canonicalize_schema_value(&mut new);
        let regions = Found::new(regions);
        let keywords = plain_keywords(&old, &new, &members, &regions);
        let mut changes = value_changes(&old, &new);
        changes.extend(members);
        Plain {
            uncollapsed: Some(regions.mark(changes)),
            keywords,
            unreported: Vec::new(),
        }
    }

    /// The changes between the components of one pair (see
    /// [`Self::local_changes`]), with one for a reference that names another.
    fn pair_changes(
        &self,
        (old, new): &(String, String),
    ) -> (Vec<Local>, Option<Plain>, Vec<RefEdge>) {
        let old_val = self.resolver.old.component_value_rc(old);
        let new_val = self.resolver.new.component_value_rc(new);
        let (mut changes, plain, edges) = self.local_changes(&old_val, &new_val, true);
        // A reference retargeted to a differently named component is a
        // change even when the two shapes match: generated clients and
        // typed consumers depend on the name. Review either way.
        if old != new {
            // Never inside either component: it does not fail closed.
            changes.insert(
                0,
                (
                    ValueChange::new(
                        "/$ref",
                        ValueChangeKind::Changed {
                            old: Value::String(old.clone()),
                            new: Value::String(new.clone()),
                        },
                    ),
                    None,
                ),
            );
        }
        (changes, plain, edges)
    }

    /// Compares every component pair the recorded uses reach, once each, and
    /// returns their changes: per pair (in old-document then new-document
    /// component order), per change, one record per usage direction that
    /// reaches the pair.
    pub(super) fn finish(mut self, retain_reach: bool) -> (Vec<Change>, Option<ComponentReach>) {
        let mut pairs: IndexSet<(String, String)> = IndexSet::new();
        let intern = |edge: RefEdge, pairs: &mut IndexSet<(String, String)>| Target {
            to: pairs.insert_full(edge.names).0,
            at: edge.at,
            mask: Mask {
                hidden: edge.mask,
                visible_bound: edge.visible_bound,
            },
            negated: edge.negated,
            open: Open {
                may_overlap: edge.may_overlap,
                siblings_unclear: edge.siblings_unclear,
            },
            root: edge.root,
        };
        let use_targets: Targets = self
            .use_edges
            .iter()
            .map(|edges| {
                edges
                    .iter()
                    .map(|edge| intern(edge.clone(), &mut pairs))
                    .collect()
            })
            .collect();

        // Breadth-first over pairs: each is compared exactly once, so the
        // work is linear in the size of the changed components no matter how
        // many reference paths reach them.
        let mut pair_targets: Targets = Vec::new();
        let mut pair_changes: Vec<Vec<Local>> = Vec::new();
        // Per pair: its changes as seen through an overlay that voids the
        // respelling rules at its root, when they differ from `pair_changes`.
        let mut pair_plain: Vec<Option<Plain>> = Vec::new();
        // The pairs whose comparison inlined something.
        let mut inlined: Vec<usize> = Vec::new();
        let mut next = 0;
        let mut repeated = false;
        let reach = loop {
            while next < pairs.len() {
                let before = self.inlined.total();
                let (changes, plain, edges) =
                    self.pair_changes(pairs.get_index(next).expect("interned"));
                if self.inlined.total() > before {
                    inlined.push(next);
                }
                pair_changes.push(changes);
                pair_plain.push(plain);
                pair_targets.push(
                    edges
                        .into_iter()
                        .map(|edge| intern(edge, &mut pairs))
                        .collect(),
                );
                next += 1;
            }
            let reach = Reach::new(&pairs, &use_targets, &pair_targets);
            // Every change names all the uses that reach it, so many uses of
            // what inlining multiplied add up too, to as much again. A pair past
            // that is compared once more with nothing left to inline. What that
            // leaves of the walk's budget may expand a reference refused before,
            // so its edges replace the old ones, and any pair they add is
            // compared as well.
            let over = past_copy_limit(&inlined, &pair_changes, &reach);
            if over.is_empty() {
                break reach;
            }
            self.inlined.exhaust();
            // New edges can bring new uses. The second time every pair is
            // compared again, so there is no fourth round.
            let again = if repeated { inlined.clone() } else { over };
            repeated = true;
            inlined.retain(|index| !again.contains(index));
            for index in again {
                let (changes, plain, edges) =
                    self.pair_changes(pairs.get_index(index).expect("interned"));
                pair_changes[index] = changes;
                pair_plain[index] = plain;
                pair_targets[index] = edges
                    .into_iter()
                    .map(|edge| intern(edge, &mut pairs))
                    .collect();
            }
        };
        let components = ComponentReach {
            reach,
            pairs,
            uses: std::mem::take(&mut self.uses),
        };

        // One list per pair: its changes, then what only an overlay shows. `Seen`
        // says which uses a record is for.
        let pair_records: Vec<Vec<(&Local, Seen)>> = pair_changes
            .iter()
            .zip(&pair_plain)
            .zip(&components.pairs)
            .map(|((changes, plain), (old, new))| {
                let Some(plain) = plain else {
                    return changes.iter().map(|local| (local, Seen::ALL)).collect();
                };
                // A retarget is no part of either schema.
                let (retarget, changes) = changes.split_at(usize::from(old != new));
                let retarget = retarget.iter().map(|local| (local, Seen::ALL));
                retarget.chain(plain.records(changes)).collect()
            })
            .collect();
        let mut changed: Vec<usize> = (0..components.pairs.len())
            .filter(|&index| !pair_records[index].is_empty())
            .collect();
        changed.sort_by_cached_key(|&index| {
            let (old, new) = components.pairs.get_index(index).expect("interned");
            (
                self.resolver.old.position(old),
                self.resolver.new.position(new),
                old.clone(),
                new.clone(),
            )
        });

        let mut out = Vec::new();
        for index in changed {
            let (old, new) = components.pairs.get_index(index).expect("interned");
            let component = ComponentRef {
                old: old.clone(),
                new: new.clone(),
            };
            // A side that does not deserialise as a schema (#188) makes the
            // pair's own changes fail closed; the retarget record (first,
            // when the names differ) is not inside either entry.
            let unparsed = self.resolver.old.is_unparsed(old) || self.resolver.new.is_unparsed(new);
            // The records of this pair whose verdict what is open decides, by
            // pointer. Only these can be the same change twice: found with the
            // flag inside the component, and given it by a use.
            let mut overlapping: HashMap<String, Vec<(usize, Vec<usize>)>> = HashMap::new();
            for (position, ((change, closed), seen)) in pair_records[index].iter().enumerate() {
                let retarget = old != new && position == 0;
                let fail_closed = if retarget {
                    None
                } else if unparsed {
                    Some(FailClosed::UnparsedDefinition)
                } else {
                    *closed
                };
                let reaching = components.reach.uses_of(index, &change.pointer, *seen);
                // Uses that reach the pair through a member of a `oneOf` that may
                // overlap another are a record of their own where that decides the
                // severity, which it never does through `not`; and so are those that
                // reach it through siblings that leave open what is in force.
                let matters = Open {
                    may_overlap: !change.evidence.may_overlap && overlap_matters(change),
                    siblings_unclear: !change.evidence.siblings_unclear && siblings_matter(change),
                };
                for direction in [Direction::Request, Direction::Response] {
                    // Plain uses keep the directional verdict; uses reaching
                    // the pair through `not` are a separate, Review record.
                    let ways = Open::ALL.into_iter().map(|open| (false, open));
                    for (negated, open) in ways.chain([(true, Open::default())]) {
                        if open.and(matters) != open {
                            continue;
                        }
                        let mut uses: Vec<usize> = reaching
                            .iter()
                            .filter(|path| {
                                path.negated == negated
                                    && (negated || path.open.and(matters) == open)
                            })
                            .map(|path| path.from)
                            .filter(|&from| components.uses[from].direction() == direction)
                            .collect();
                        uses.dedup();
                        if uses.is_empty() {
                            continue;
                        }
                        let mut change = change.clone();
                        change.evidence.may_overlap |= open.may_overlap;
                        change.evidence.siblings_unclear |= open.siblings_unclear;
                        let named = |uses: &[usize]| -> Vec<SchemaUse> {
                            let uses = uses.iter().map(|&from| components.uses[from].clone());
                            uses.collect()
                        };
                        if change.evidence.may_overlap || change.evidence.siblings_unclear {
                            let twins = overlapping.entry(change.pointer.clone()).or_default();
                            let twin = twins.iter_mut().find(|(at, _)| {
                                let twin: &Change = &out[*at];
                                matches!(&twin.kind, ChangeKind::ComponentSchemaChanged {
                                    direction: d, change: c, negated: n, fail_closed: f, ..
                                } if (*d, *n, *f) == (direction, negated, fail_closed)
                                    && *c == change)
                            });
                            if let Some((at, from)) = twin {
                                from.extend(uses);
                                from.sort_unstable();
                                from.dedup();
                                let all = named(from);
                                let twin: &mut Change = &mut out[*at];
                                twin.endpoint = all[0].endpoint.clone();
                                if let ChangeKind::ComponentSchemaChanged { uses, .. } =
                                    &mut twin.kind
                                {
                                    *uses = all;
                                }
                                continue;
                            }
                            twins.push((out.len(), uses.clone()));
                        }
                        let uses = named(&uses);
                        out.push(Change {
                            endpoint: uses[0].endpoint.clone(),
                            kind: ChangeKind::ComponentSchemaChanged {
                                component: component.clone(),
                                direction,
                                change,
                                negated,
                                fail_closed,
                                uses,
                            },
                        });
                    }
                }
            }
        }
        (out, retain_reach.then_some(components))
    }
}

/// The structural differ's reaching uses, optionally retained for the
/// OpenAPI description pass.
pub(crate) struct ComponentReach {
    reach: Reach,
    pairs: IndexSet<(String, String)>,
    uses: Vec<SchemaUse>,
}

#[cfg(feature = "openapi")]
impl ComponentReach {
    /// Uses of an edit to a named component present on both sides. A
    /// description fact combines request and response uses, including paths
    /// through `not`, in one review fact.
    pub(crate) fn uses_of_named(
        &self,
        name: &str,
        pointer: &str,
    ) -> impl Iterator<Item = &SchemaUse> {
        self.pairs
            .get_index_of(&(name.to_owned(), name.to_owned()))
            .into_iter()
            .flat_map(|index| {
                let mut uses = self.reach.uses_of(index, pointer, Seen::ALL);
                // Not once per way to get there.
                uses.dedup_by_key(|path| (path.from, path.negated));
                uses
            })
            .map(|path| &self.uses[path.from])
    }
}

/// Which of a pair's reaching uses see one of its records, by the overlay they
/// reach its root through (`RespelledRule::voided_by`).
#[derive(Clone, Copy, PartialEq)]
struct Seen {
    /// Where the pair was compared as one member of a union, whether that
    /// comparison has the record. Only a use whose overlay leaves it in force
    /// sees that comparison; the two below are for the others, and for a pair that
    /// was not compared like that.
    collapsed: Option<bool>,
    /// The respelling rule that decides about the record, if one does.
    rule: Option<RespelledRule>,
    /// Whether it is reported with that rule in force, and with it voided.
    on: bool,
    off: bool,
    /// Whether only a use sees it that reaches the root of the pair through siblings, and
    /// where it is open what is in force ([`RefEdge::siblings_unclear`]).
    only_open: bool,
}

impl Seen {
    const ALL: Self = Self {
        collapsed: None,
        rule: None,
        on: true,
        off: true,
        only_open: false,
    };

    fn through(self, mask: &Mask) -> bool {
        match self.collapsed {
            Some(collapsed) if !mask.constrains() => collapsed,
            _ if self.rule.is_some_and(|rule| rule.voided_by(&mask.hidden)) => self.off,
            _ => self.on,
        }
    }
}

/// The respelling rule that decides how `change` is reported, if it is under a
/// root keyword one reads. Of a union that is only a member that came or went and
/// accepts `null`: every other change of a member is the same whatever the rule
/// does.
fn root_rule(change: &ValueChange) -> Option<RespelledRule> {
    let key = top_key(&change.pointer)?;
    let rule = RespelledRule::of_keyword(&key)?;
    let is_null_member = || match &change.kind {
        ValueChangeKind::Added(member) | ValueChangeKind::Removed(member) => {
            change.pointer.matches('/').count() == 2
                && (writes_null(member) || change.evidence.accepts_null)
        }
        ValueChangeKind::Changed { .. } => false,
    };
    (!UNIONS.contains(&key.as_str()) || is_null_member()).then_some(rule)
}

/// What a use sees of a pair through an overlay that voids a rule at its root.
struct Plain {
    /// Every change, for a pair that was compared as one member of a union
    /// ([`RespelledRule::Collapsed`]), when compared keyword by keyword instead.
    uncollapsed: Option<Vec<Local>>,
    /// The changes of the keywords a respelling rule reads with those rules off,
    /// if one applied. The others are the same.
    keywords: Option<Vec<Local>>,
    /// The bounds at the root that changed only as they are written ([`unreported`]).
    unreported: Vec<Local>,
}

impl Plain {
    /// The records of a pair whose own comparison found `changes`, one for each
    /// that some use can see, with who sees it.
    fn records<'c>(&'c self, changes: &'c [Local]) -> Vec<(&'c Local, Seen)> {
        let on = self.uncollapsed.as_deref().unwrap_or(changes);
        let off = self.keywords.as_deref();
        let by_pointer = |locals: &'c [Local]| {
            let mut map: HashMap<&str, Vec<&Local>> = HashMap::new();
            for local in locals {
                map.entry(&local.0.pointer).or_default().push(local);
            }
            map
        };
        let (own, on_map) = (by_pointer(changes), by_pointer(on));
        let off_map = by_pointer(off.unwrap_or_default());
        let holds = |map: &HashMap<&str, Vec<&Local>>, local: &Local| {
            map.get(local.0.pointer.as_str())
                .is_some_and(|same| same.contains(&local))
        };
        let seen = |local: &Local| {
            let rule = off.and_then(|_| root_rule(&local.0));
            let on = holds(&on_map, local);
            Seen {
                collapsed: self.uncollapsed.as_ref().map(|_| holds(&own, local)),
                rule,
                on,
                off: rule.map_or(on, |_| holds(&off_map, local)),
                only_open: false,
            }
        };
        let ends = |changes: &[Local]| -> Vec<End> {
            let changes = changes.iter().map(|(change, _)| change);
            changes.filter_map(end_of).collect()
        };
        let (said_on, said_off) = (ends(on), ends(off.unwrap_or(on)));
        let unreported = self.unreported.iter().map(move |local| {
            let is_new = |said: &[End]| end_of(&local.0).is_none_or(|end| !said.contains(&end));
            let seen = Seen {
                rule: Some(RespelledRule::Bounds),
                on: is_new(&said_on),
                off: is_new(&said_off),
                only_open: true,
                ..Seen::ALL
            };
            (local, seen)
        });
        let only_on = on.iter().filter(|local| !holds(&own, local));
        let only_off = off.unwrap_or_default().iter();
        let only_off = only_off.filter(|local| !holds(&own, local) && !holds(&on_map, local));
        changes
            .iter()
            .chain(only_on)
            .chain(only_off)
            .map(|local| (local, seen(local)))
            .chain(unreported)
            .collect()
    }
}

/// One local change and why it fails closed, if it does.
type Local = (ValueChange, Option<FailClosed>);

/// The end of a bound at the root that a change is about.
fn end_of(change: &ValueChange) -> Option<End> {
    let key = top_key(&change.pointer)?;
    End::all().find(|end| end.keywords().contains(&key.as_str()))
}

/// What the walk that found the changes of a pair says of parts of it.
struct Found {
    closed: ClosedRegions,
    unclear: ClosedRegions<()>,
}

impl Found {
    fn new(regions: Regions) -> Self {
        Found {
            closed: ClosedRegions::new(regions.closed),
            unclear: ClosedRegions::new(regions.unclear),
        }
    }

    /// Each change with why it fails closed, and with what is not certain about it.
    fn mark(&self, changes: Vec<ValueChange>) -> Vec<Local> {
        let mark = |mut change: ValueChange| {
            let reason = self.closed.at(&change.pointer);
            change.evidence.siblings_unclear =
                self.unclear.at(&change.pointer).is_some() && siblings_matter(&change);
            (change, reason)
        };
        changes.into_iter().map(mark).collect()
    }
}

/// [`super::plain_root_keywords`] with the changes the resolver found itself. Of a bound
/// it found what the comparison does not say ([`super::bounds::unreported`]).
fn plain_keywords(
    old: &Value,
    new: &Value,
    members: &[ValueChange],
    regions: &Found,
) -> Option<Vec<Local>> {
    let mut plain = super::plain_root_keywords(old, new)?;
    let said: Vec<End> = plain.iter().filter_map(end_of).collect();
    let ruled = members
        .iter()
        .filter(|change| root_rule(change).is_some())
        .filter(|change| end_of(change).is_none_or(|end| !said.contains(&end)));
    plain.extend(ruled.cloned());
    Some(regions.mark(plain))
}

/// One schema pair's local changes, relevant edges and kept weight.
type Compared = (Vec<Local>, Vec<RefEdge>, usize);

/// What one change takes in a report beside its values, in the same unit: the
/// change, its facts, and what says where it is.
const KEPT_PER_CHANGE: usize = 16;

/// The pairs of `inlined` whose changes, one copy per use that sees them, take
/// more than [`DIFF_KEPT_LIMIT`] together with those before them.
fn past_copy_limit(inlined: &[usize], pair_changes: &[Vec<Local>], reach: &Reach) -> Vec<usize> {
    let mut copies = 0;
    let mut over = Vec::new();
    for &index in inlined {
        // Which uses see a change depends on its top-level key alone.
        let mut uses: HashMap<Option<String>, usize> = HashMap::new();
        let more: usize = pair_changes[index]
            .iter()
            .filter(|(change, _)| super::value::leaves_grammar(&change.pointer))
            .map(|(change, _)| {
                *uses.entry(top_key(&change.pointer)).or_insert_with(|| {
                    let mut uses = reach.uses_of(index, &change.pointer, Seen::ALL);
                    uses.dedup_by_key(|path| (path.from, path.negated));
                    uses.len().saturating_sub(1)
                })
            })
            .sum();
        if copies + more <= DIFF_KEPT_LIMIT {
            copies += more;
        } else {
            over.push(index);
        }
    }
    over
}

/// What `changes` hold on to, as [`DiffInlined::keep`] counts it.
pub(crate) fn weight_of<'c>(changes: impl IntoIterator<Item = &'c ValueChange>) -> usize {
    changes
        .into_iter()
        .map(|change| {
            let values = match &change.kind {
                ValueChangeKind::Added(value) | ValueChangeKind::Removed(value) => weight(value),
                ValueChangeKind::Changed { old, new } => weight(old) + weight(new),
            };
            KEPT_PER_CHANGE + change.pointer.len() / 64 + values
        })
        .sum()
}

/// What reaches the next component through an alias. Only hidden keys
/// suppress changes. A visible bound still prevents union collapse.
#[derive(Clone, Default, Hash, PartialEq, Eq)]
struct Mask {
    hidden: Vec<String>,
    visible_bound: bool,
}

impl Mask {
    fn is_empty(&self) -> bool {
        self.hidden.is_empty() && !self.visible_bound
    }

    fn constrains(&self) -> bool {
        self.visible_bound || RespelledRule::Collapsed.voided_by(&self.hidden)
    }
}

/// One edge as the reachability search sees it (see [`RefEdge`]).
struct Target {
    to: usize,
    at: Option<String>,
    mask: Mask,
    negated: bool,
    open: Open,
    root: RootUnion,
}

/// What a reference on the way leaves open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Open {
    /// It is in a member of a `oneOf` that may overlap another.
    may_overlap: bool,
    /// Its siblings may hide a change of its target ([`RefEdge::siblings_unclear`]).
    siblings_unclear: bool,
}

impl Open {
    const ALL: [Self; 4] = [
        Open::new(false, false),
        Open::new(false, true),
        Open::new(true, false),
        Open::new(true, true),
    ];

    const fn new(may_overlap: bool, siblings_unclear: bool) -> Self {
        Open {
            may_overlap,
            siblings_unclear,
        }
    }

    fn and(self, other: Self) -> Self {
        Open::new(
            self.may_overlap && other.may_overlap,
            self.siblings_unclear && other.siblings_unclear,
        )
    }

    fn or(self, other: Self) -> Self {
        Open::new(
            self.may_overlap || other.may_overlap,
            self.siblings_unclear || other.siblings_unclear,
        )
    }
}

type Targets = Vec<Vec<Target>>;

/// A use that reaches a pair, and what is on the way.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Path {
    /// The use, as an index into the collector's `uses`.
    from: usize,
    /// Through a `not`.
    negated: bool,
    open: Open,
}

/// The first decoded token of a pointer into a component, or `None` at the
/// root.
fn top_key(pointer: &str) -> Option<String> {
    pointer
        .split('/')
        .nth(1)
        .map(|token| crate::utils::decode_json_pointer_token(token).into_owned())
}

/// Which uses reach which pairs.
///
/// Without overlays, or anything they leave open (the normal case), a pair is reached by every use whose
/// edges lead to it, found by a reverse search per pair. With an overlay
/// (a `$ref` whose siblings override its target), the keys it masks hide
/// the target's changes under them through that edge, and the target's own
/// edges under them; a forward search per use tracks the mask each pair is
/// entered with. The states are (pair, mask), so the search is polynomial.
enum Reach {
    /// The pairs and the uses that hold a reference to each pair, and whether it
    /// is in a member of a `oneOf` that may overlap another.
    Reverse {
        pair_sources: Vec<Vec<(usize, bool)>>,
        use_sources: Vec<Vec<(usize, bool)>>,
    },
    /// Per pair, each reaching path with the mask it arrives with.
    Forward(Vec<Vec<(Path, Mask)>>),
}

impl Reach {
    fn new(
        pairs: &IndexSet<(String, String)>,
        use_targets: &Targets,
        pair_targets: &Targets,
    ) -> Self {
        let plain = use_targets
            .iter()
            .chain(pair_targets)
            .flatten()
            .all(|target| {
                target.mask.is_empty() && !target.negated && !target.open.siblings_unclear
            });
        // Without a mask nobody sees what only a mask shows.
        let shown = |target: &&Target| target.root != RootUnion::Refused;
        if plain {
            let mut pair_sources = vec![Vec::new(); pairs.len()];
            for (from, targets) in pair_targets.iter().enumerate() {
                for target in targets.iter().filter(shown) {
                    pair_sources[target.to].push((from, target.open.may_overlap));
                }
            }
            let mut use_sources = vec![Vec::new(); pairs.len()];
            for (use_index, targets) in use_targets.iter().enumerate() {
                for target in targets {
                    use_sources[target.to].push((use_index, target.open.may_overlap));
                }
            }
            return Reach::Reverse {
                pair_sources,
                use_sources,
            };
        }
        let mut reached: Vec<Vec<(Path, Mask)>> = vec![Vec::new(); pairs.len()];
        for (from, targets) in use_targets.iter().enumerate() {
            let mut seen: HashSet<(usize, Mask, bool, Open)> = HashSet::new();
            let mut stack: Vec<(usize, Mask, bool, Open)> = targets
                .iter()
                .map(|target| {
                    let mask = target.mask.clone();
                    (target.to, mask, target.negated, target.open)
                })
                .collect();
            while let Some((pair, mask, negated, open)) = stack.pop() {
                if !seen.insert((pair, mask.clone(), negated, open)) {
                    continue;
                }
                for target in &pair_targets[pair] {
                    // The comparison that found the edge is not the one a use
                    // with such an overlay sees.
                    let voided = mask.constrains();
                    if voided && target.root == RootUnion::Collapsed
                        || !voided && target.root == RootUnion::Refused
                    {
                        continue;
                    }
                    let next = match &target.at {
                        // Under a masked key the overlay replaced it.
                        Some(key) if mask.hidden.contains(key) => continue,
                        Some(_) => target.mask.clone(),
                        // An alias passes the overlay on to its target.
                        None => {
                            let mut next = mask.clone();
                            next.visible_bound |= target.mask.visible_bound;
                            next.hidden.extend(target.mask.hidden.iter().cloned());
                            next.hidden.sort();
                            next.hidden.dedup();
                            next
                        }
                    };
                    // Once through `not`, always: any `not` on the path
                    // reverses the directions beneath it.
                    let negated = negated || target.negated;
                    // `oneOf` members do not add up like that, but one that may
                    // overlap leaves everything beneath it open, and so do siblings
                    // that may hide something.
                    stack.push((target.to, next, negated, open.or(target.open)));
                }
                let path = Path {
                    from,
                    negated,
                    open,
                };
                reached[pair].push((path, mask));
            }
        }
        Reach::Forward(reached)
    }

    /// Every use that sees a change at `pointer` in pair `target`, ascending, and
    /// how (a use reaching the pair in several ways is listed once for each).
    fn uses_of(&self, target: usize, pointer: &str, seen: Seen) -> Vec<Path> {
        match self {
            // No overlay anywhere: nothing is seen through one.
            Reach::Reverse { .. } if seen.only_open || !seen.through(&Mask::default()) => {
                Vec::new()
            }
            Reach::Reverse {
                pair_sources,
                use_sources,
            } => reaching_uses(target, pair_sources, use_sources),
            Reach::Forward(reached) => {
                let key = top_key(pointer);
                let mut uses: Vec<Path> = reached[target]
                    .iter()
                    .filter(|(_, mask)| key.as_ref().is_none_or(|key| !mask.hidden.contains(key)))
                    .filter(|(_, mask)| seen.through(mask))
                    .filter(|(path, mask)| {
                        !seen.only_open || path.open.siblings_unclear && !mask.is_empty()
                    })
                    .map(|(path, _)| *path)
                    .collect();
                uses.sort_unstable();
                uses.dedup();
                uses
            }
        }
    }
}

/// Every use whose reference closure contains pair `target`, ascending, and
/// whether a way there leads through a `oneOf` member that may overlap another. The
/// search visits each pair at most once with and once without one behind it.
fn reaching_uses(
    target: usize,
    pair_sources: &[Vec<(usize, bool)>],
    use_sources: &[Vec<(usize, bool)>],
) -> Vec<Path> {
    let mut visited = vec![[false; 2]; pair_sources.len()];
    let mut stack = vec![(target, false)];
    visited[target][0] = true;
    let mut uses = Vec::new();
    while let Some((pair, behind)) = stack.pop() {
        uses.extend(use_sources[pair].iter().map(|&(from, may_overlap)| Path {
            from,
            negated: false,
            open: Open::new(may_overlap || behind, false),
        }));
        for &(source, may_overlap) in &pair_sources[pair] {
            let behind = behind || may_overlap;
            if !visited[source][usize::from(behind)] {
                visited[source][usize::from(behind)] = true;
                stack.push((source, behind));
            }
        }
    }
    uses.sort_unstable();
    uses.dedup();
    uses
}
