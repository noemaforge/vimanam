//! Compares `$ref` targets as edges: every schema use (a parameter, a request
//! body, a response) is compared locally with [`PairResolver::localize`], which
//! records each pair of component names that both sides reference at the same
//! position. Each `(old component, new component)` pair is then compared once,
//! the same way, and its changes are reported once per usage direction with
//! every use that reaches it (directly or through other changed or
//! retargeted components) listed beside them.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::RespelledRule;

use indexmap::IndexSet;
use serde_json::Value;

use super::{
    Change, ChangeKind, ComponentRef, Direction, FailClosed, SchemaUse, ValueChange,
    ValueChangeKind, value_changes,
};
use crate::resolve::{ClosedRegions, DIFF_KEPT_LIMIT, DiffInlined, PairResolver, RefEdge, weight};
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
    /// `overlaid`, also what the root keywords a respelling rule reads report
    /// with the rules off (`plain_root_keywords`), when a rule applied: what a
    /// use sees through an overlay that voids the rule.
    fn local_changes(
        &self,
        old_value: &Value,
        new_value: &Value,
        overlaid: bool,
    ) -> (Vec<Local>, Option<Vec<Local>>, Vec<RefEdge>) {
        let (mut edges, mut members, mut closed) = (Vec::new(), Vec::new(), Vec::new());
        let (inlined_before, was_spent) = (self.inlined.total(), self.inlined.is_spent());
        let (mut old, mut new) = self.resolver.localize_for_diff(
            old_value,
            new_value,
            &mut edges,
            &mut members,
            &mut closed,
            &self.inlined,
        );
        canonicalize_schema_value(&mut old);
        canonicalize_schema_value(&mut new);
        let closed = ClosedRegions::new(closed);
        let locals = |changes: Vec<ValueChange>| -> Vec<Local> {
            changes
                .into_iter()
                .map(|change| {
                    let reason = closed.at(&change.pointer);
                    (change, reason)
                })
                .collect()
        };
        let plain = overlaid
            .then(|| super::plain_root_keywords(&old, &new))
            .flatten()
            .map(|mut plain| {
                plain.extend(
                    members
                        .iter()
                        .filter(|change| root_rule(&change.pointer).is_some())
                        .cloned(),
                );
                locals(plain)
            });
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

    /// The changes between the components of one pair (see
    /// [`Self::local_changes`]), with one for a reference that names another.
    fn pair_changes(
        &self,
        (old, new): &(String, String),
    ) -> (Vec<Local>, Option<Vec<Local>>, Vec<RefEdge>) {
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
                    ValueChange {
                        pointer: "/$ref".to_string(),
                        kind: ValueChangeKind::Changed {
                            old: Value::String(old.clone()),
                            new: Value::String(new.clone()),
                        },
                    },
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
            mask: edge.mask,
            negated: edge.negated,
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
        let mut pair_plain: Vec<Option<Vec<Local>>> = Vec::new();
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

        // One list per pair: its changes, then what the root keywords report
        // with a respelling rule off. `Seen` says which uses a record is for.
        // Only records under `enum`, `const` and `nullable` at the root can
        // differ between the two views.
        let pair_records: Vec<Vec<(&Local, Seen)>> =
            pair_changes
                .iter()
                .zip(&pair_plain)
                .map(|(changes, plain)| {
                    let Some(plain) = plain else {
                        return changes.iter().map(|local| (local, Seen::All)).collect();
                    };
                    let by_pointer = |locals: &'_ mut dyn Iterator<Item = &'_ Local>| {
                        let mut map: HashMap<String, Vec<Local>> = HashMap::new();
                        for local in locals {
                            map.entry(local.0.pointer.clone())
                                .or_default()
                                .push(local.clone());
                        }
                        map
                    };
                    let holds = |map: &HashMap<String, Vec<Local>>, local: &Local| {
                        map.get(&local.0.pointer)
                            .is_some_and(|same| same.contains(local))
                    };
                    let off = by_pointer(&mut plain.iter());
                    let on = by_pointer(
                        &mut changes
                            .iter()
                            .filter(|local| root_rule(&local.0.pointer).is_some()),
                    );
                    changes
                        .iter()
                        .map(|local| match root_rule(&local.0.pointer) {
                            Some(rule) if !holds(&off, local) => (local, Seen::On(rule)),
                            _ => (local, Seen::All),
                        })
                        .chain(plain.iter().filter(|local| !holds(&on, local)).filter_map(
                            |local| Some((local, Seen::Off(root_rule(&local.0.pointer)?))),
                        ))
                        .collect()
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
                for direction in [Direction::Request, Direction::Response] {
                    // Plain uses keep the directional verdict; uses reaching
                    // the pair through `not` are a separate, Review record.
                    for negated in [false, true] {
                        let uses: Vec<SchemaUse> = reaching
                            .iter()
                            .filter(|(_, through_not)| *through_not == negated)
                            .map(|&(use_index, _)| &components.uses[use_index])
                            .filter(|use_| use_.direction() == direction)
                            .cloned()
                            .collect();
                        if uses.is_empty() {
                            continue;
                        }
                        out.push(Change {
                            endpoint: uses[0].endpoint.clone(),
                            kind: ChangeKind::ComponentSchemaChanged {
                                component: component.clone(),
                                direction,
                                change: change.clone(),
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
            .flat_map(|index| self.reach.uses_of(index, pointer, Seen::All))
            .map(|(index, _)| &self.uses[index])
    }
}

/// Which of a pair's reaching uses see one of its records: every use, or
/// only those that reach its root with the respelling rule the record depends
/// on in force (`On`) or voided by an overlay (`Off`,
/// `RespelledRule::voided_by`).
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    All,
    On(RespelledRule),
    Off(RespelledRule),
}

/// The respelling rule that decides how a record at `pointer` is reported, if
/// it is under a root keyword one reads.
fn root_rule(pointer: &str) -> Option<RespelledRule> {
    RespelledRule::of_keyword(&top_key(pointer)?)
}

/// One local change and why it fails closed, if it does.
type Local = (ValueChange, Option<FailClosed>);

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
                    let uses = reach.uses_of(index, &change.pointer, Seen::All);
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

/// One edge as the reachability search sees it (see [`RefEdge`]).
struct Target {
    to: usize,
    at: Option<String>,
    mask: Vec<String>,
    negated: bool,
}

type Targets = Vec<Vec<Target>>;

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
/// Without overlays (the normal case) a pair is reached by every use whose
/// edges lead to it, found by a reverse search per pair. With an overlay
/// (a `$ref` whose siblings override its target), the keys it masks hide
/// the target's changes under them through that edge, and the target's own
/// edges under them; a forward search per use tracks the mask each pair is
/// entered with. The states are (pair, mask), so the search is polynomial.
enum Reach {
    Reverse {
        pair_sources: Vec<Vec<usize>>,
        use_sources: Vec<Vec<usize>>,
    },
    /// Per pair, each reaching use with every mask it arrives with and
    /// whether that path passed through `not`.
    Forward(Vec<Vec<(usize, Vec<String>, bool)>>),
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
            .all(|target| target.mask.is_empty() && !target.negated);
        if plain {
            let mut pair_sources = vec![Vec::new(); pairs.len()];
            for (from, targets) in pair_targets.iter().enumerate() {
                for target in targets {
                    pair_sources[target.to].push(from);
                }
            }
            let mut use_sources = vec![Vec::new(); pairs.len()];
            for (use_index, targets) in use_targets.iter().enumerate() {
                for target in targets {
                    use_sources[target.to].push(use_index);
                }
            }
            return Reach::Reverse {
                pair_sources,
                use_sources,
            };
        }
        let mut reached: Vec<Vec<(usize, Vec<String>, bool)>> = vec![Vec::new(); pairs.len()];
        for (use_index, targets) in use_targets.iter().enumerate() {
            let mut seen: HashSet<(usize, Vec<String>, bool)> = HashSet::new();
            let mut stack: Vec<(usize, Vec<String>, bool)> = targets
                .iter()
                .map(|target| (target.to, target.mask.clone(), target.negated))
                .collect();
            while let Some((pair, mask, negated)) = stack.pop() {
                if !seen.insert((pair, mask.clone(), negated)) {
                    continue;
                }
                for target in &pair_targets[pair] {
                    let next = match &target.at {
                        // Under a masked key the overlay replaced it.
                        Some(key) if mask.contains(key) => continue,
                        Some(_) => target.mask.clone(),
                        // An alias passes the overlay on to its target.
                        None => {
                            let mut next = mask.clone();
                            next.extend(target.mask.iter().cloned());
                            next.sort();
                            next.dedup();
                            next
                        }
                    };
                    // Once through `not`, always: any `not` on the path
                    // reverses the directions beneath it.
                    stack.push((target.to, next, negated || target.negated));
                }
                reached[pair].push((use_index, mask, negated));
            }
        }
        Reach::Forward(reached)
    }

    /// Every use (index into the collector's `uses`, ascending) that sees a
    /// change at `pointer` in pair `target`, with whether it sees it through
    /// `not` (a use reaching the pair both ways is listed both ways).
    fn uses_of(&self, target: usize, pointer: &str, seen: Seen) -> Vec<(usize, bool)> {
        match self {
            // No overlay anywhere: nothing is seen through one.
            Reach::Reverse { .. } if matches!(seen, Seen::Off(_)) => Vec::new(),
            Reach::Reverse {
                pair_sources,
                use_sources,
            } => reaching_uses(target, pair_sources, use_sources)
                .into_iter()
                .map(|use_index| (use_index, false))
                .collect(),
            Reach::Forward(reached) => {
                let key = top_key(pointer);
                let mut uses: Vec<(usize, bool)> = reached[target]
                    .iter()
                    .filter(|(_, mask, _)| key.as_ref().is_none_or(|key| !mask.contains(key)))
                    .filter(|(_, mask, _)| match seen {
                        Seen::All => true,
                        Seen::On(rule) => !rule.voided_by(mask),
                        Seen::Off(rule) => rule.voided_by(mask),
                    })
                    .map(|(use_index, _, negated)| (*use_index, *negated))
                    .collect();
                uses.sort_unstable();
                uses.dedup();
                uses
            }
        }
    }
}

/// Every use (index into the collector's `uses`, ascending) whose reference
/// closure contains pair `target`.
fn reaching_uses(
    target: usize,
    pair_sources: &[Vec<usize>],
    use_sources: &[Vec<usize>],
) -> Vec<usize> {
    let mut visited = vec![false; pair_sources.len()];
    let mut stack = vec![target];
    visited[target] = true;
    let mut uses = Vec::new();
    while let Some(pair) = stack.pop() {
        uses.extend_from_slice(&use_sources[pair]);
        for &source in &pair_sources[pair] {
            if !visited[source] {
                visited[source] = true;
                stack.push(source);
            }
        }
    }
    uses.sort_unstable();
    uses.dedup();
    uses
}
