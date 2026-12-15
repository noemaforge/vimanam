//! `PairResolver`: an old and a new document, and the reference-edge walk that
//! turns positions where both sides reference a component into edges.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[cfg(test)]
use indexmap::IndexMap;

use serde_json::{Map, Value};

use crate::diff::{FailClosed, ValueChange, diff_set_member, pointer_of, set_member_rewritten};
use crate::models::{ApiDocumentation, Schema};

use super::doc::DocResolver;
use super::inspect::{
    collect_refs, collect_schema_refs, contains_ref, schema_json, schema_refs_all_stable,
    schemas_identical, sorted_text, value_refs_all_stable,
};
use super::refname::{Role, component_ref, overlay_keys, reference_name};
use super::walk::{Expansion, LocalWalk};

/// The resolvers of an old and a new document, plus which component names may
/// resolve differently between them.
pub(crate) struct PairResolver<'a> {
    pub(crate) old: DocResolver<'a>,
    pub(crate) new: DocResolver<'a>,
    /// Component names whose own serialized value differs between the two
    /// documents, or that exist on only one side.
    modified: HashSet<String>,
    /// Component names whose resolved value can differ between the two
    /// documents: present on one side only, serialized differently, or
    /// referencing (transitively) such a name.
    unstable: HashSet<String>,
    /// Walks started ([`Self::localize_with_members`]), so tests can pin how
    /// many walks a diff makes (#196).
    #[cfg(test)]
    pub(crate) walks: std::cell::Cell<usize>,
}

impl<'a> PairResolver<'a> {
    /// The resolvers of two documents' schemas.
    #[cfg(test)]
    pub(crate) fn new(
        old: &'a IndexMap<String, Schema>,
        new: &'a IndexMap<String, Schema>,
    ) -> Self {
        Self::with(DocResolver::new(old), DocResolver::new(new))
    }

    /// The resolvers of two whole documents, including their `definitions`
    /// entries that do not deserialise as a schema (#188).
    pub(crate) fn for_docs(old: &'a ApiDocumentation, new: &'a ApiDocumentation) -> Self {
        Self::with(DocResolver::for_doc(old), DocResolver::for_doc(new))
    }

    fn with(old_resolver: DocResolver<'a>, new_resolver: DocResolver<'a>) -> Self {
        let mut modified = HashSet::new();
        let mut unstable = HashSet::new();
        // Referenced name -> names whose (identical) value references it.
        let mut referrers: HashMap<String, Vec<&str>> = HashMap::new();
        let old_names: HashSet<&String> = old_resolver.names().collect();
        let names = old_resolver
            .names()
            .chain(new_resolver.names().filter(|n| !old_names.contains(n)));
        let mut refs_buf: Vec<&str> = Vec::new();
        for name in names {
            if !old_resolver.declares(name) || !new_resolver.declares(name) {
                modified.insert(name.clone());
                unstable.insert(name.clone());
                continue;
            }
            if let (Some(old_schema), Some(new_schema)) = (
                old_resolver.schemas.get(name),
                new_resolver.schemas.get(name),
            ) && schemas_identical(old_schema, new_schema)
            {
                refs_buf.clear();
                collect_schema_refs(old_schema, &mut refs_buf);
                for &reference in &refs_buf {
                    if let Some(target) = reference_name(reference) {
                        referrers.entry(target).or_default().push(name);
                    }
                }
                continue;
            }
            if let (Some(old_u), Some(new_u)) = (
                old_resolver.unparsed.and_then(|u| u.get(name)),
                new_resolver.unparsed.and_then(|u| u.get(name)),
            ) && !old_resolver.schemas.contains_key(name)
                && !new_resolver.schemas.contains_key(name)
                && old_u.value == new_u.value
            {
                refs_buf.clear();
                collect_refs(&old_u.value, &mut refs_buf);
                for &reference in &refs_buf {
                    if let Some(target) = reference_name(reference) {
                        referrers.entry(target).or_default().push(name);
                    }
                }
                continue;
            }
            match (old_resolver.serialize(name), new_resolver.serialize(name)) {
                (Some(before), Some(after)) if before == after => {
                    let mut refs = Vec::new();
                    collect_refs(&before, &mut refs);
                    for reference in refs {
                        if let Some(target) = reference_name(reference) {
                            referrers.entry(target).or_default().push(name);
                        }
                    }
                }
                (before, after) => {
                    // Cache the already-serialized changed component so later
                    // lookups (localize, Type diff) avoid re-serializing it.
                    if let Some(v) = before {
                        old_resolver.cache_component(name, Some(Rc::new(v)));
                    }
                    if let Some(v) = after {
                        new_resolver.cache_component(name, Some(Rc::new(v)));
                    }
                    modified.insert(name.clone());
                    unstable.insert(name.clone());
                }
            }
        }
        let mut queue: Vec<String> = unstable.iter().cloned().collect();
        while let Some(name) = queue.pop() {
            for &referrer in referrers.get(&name).into_iter().flatten() {
                if unstable.insert(referrer.to_string()) {
                    queue.push(referrer.to_string());
                }
            }
        }

        PairResolver {
            old: old_resolver,
            new: new_resolver,
            modified,
            unstable,
            #[cfg(test)]
            walks: std::cell::Cell::new(0),
        }
    }

    /// Whether component `name`'s own serialized value differs between the two
    /// documents (or exists on one side only).
    pub(crate) fn is_component_modified(&self, name: &str) -> bool {
        self.modified.contains(name)
    }

    /// Whether the serialized schemas `before` (resolved against the old
    /// document) and `after` (against the new one) are guaranteed to resolve to identical values: they
    /// serialize identically and every reference they contain resolves to a
    /// component that is identical on both sides, transitively. Resolution is
    /// a function of the value and the referenced components alone, so the
    /// resolved values are then equal and any comparison of them is empty.
    /// `false` means only "not proven".
    pub(crate) fn values_equal(&self, before: &Value, after: &Value) -> bool {
        crate::diff::values_equal(before, after) && value_refs_all_stable(before, &self.unstable)
    }

    /// Zero-allocation fast-path variant of [`Self::values_equal`] directly over
    /// `&Schema`, falling back to serialization only when `schemas_identical` is
    /// false.
    pub(crate) fn schemas_equal(&self, old: &Schema, new: &Schema) -> bool {
        if schemas_identical(old, new) {
            return schema_refs_all_stable(old, &self.unstable);
        }
        self.values_equal(&schema_json(old), &schema_json(new))
    }

    /// Returns `None` without serializing when `old` and `new` provably resolve
    /// identically; otherwise serializes each schema once and returns them.
    pub(crate) fn serialize_if_unequal(
        &self,
        old: &Schema,
        new: &Schema,
    ) -> Option<(Value, Value)> {
        if schemas_identical(old, new) && schema_refs_all_stable(old, &self.unstable) {
            return None;
        }
        let (before, after) = (schema_json(old), schema_json(new));
        if self.values_equal(&before, &after) {
            return None;
        }
        Some((before, after))
    }

    /// `old` resolved against the old document and `new` against the new
    /// one, or `None` when [`Self::values_equal`] proves they resolve
    /// identically. Each root is serialized once for both steps.
    #[cfg(test)]
    pub(crate) fn resolve_pair(&self, old: &Schema, new: &Schema) -> Option<(Value, Value)> {
        let (before, after) = (schema_json(old), schema_json(new));
        if self.values_equal(&before, &after) {
            return None;
        }
        Some((
            self.old.resolve_value(&before),
            self.new.resolve_value(&after),
        ))
    }
}

/// A `$ref` on the old side and one on the new side at the same position,
/// each to a component its own document declares: `diff` compares each pair
/// of target names once, instead of inlining both targets at every position
/// that reaches them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct RefEdge {
    /// Old and new component names: the pair's identity.
    pub(crate) names: (String, String),
    /// The top-level key of the walked schema under which the reference
    /// sits, or `None` when the walked schema itself is the reference (an
    /// alias). A mask on the way into that schema hides edges under a masked
    /// key.
    pub(crate) at: Option<String>,
    /// The overlay: keys other than annotations that sit beside `$ref` on
    /// either side, sorted. Resolution lays them over the target, so they are
    /// compared at the reference with their effective values, and a change
    /// in the target under one of them is invisible through this edge.
    /// Empty almost always.
    pub(crate) mask: Vec<String>,
    /// Whether the reference sits at or beneath a `not` keyword of the
    /// walked schema. `not` reverses every compatibility direction, so a
    /// change reached through it is Review, as one written under it is.
    pub(crate) negated: bool,
}

impl PairResolver<'_> {
    /// Whether component `name` provably resolves identically in both
    /// documents (it is declared, unchanged, and reaches only such
    /// components). A `(name, name)` edge to it can produce no change.
    pub(crate) fn is_stable(&self, name: &str) -> bool {
        !self.unstable.contains(name)
    }

    /// For an unmodified component paired with itself (`old == new`), extracts
    /// every relevant `(target, target)` edge `localize(value, value)` would
    /// record in identical walk order and returns `true` when
    /// `localize(value, value)` is guaranteed to return equal `(left, right)`.
    /// Returns `false` if any `Role::Value` or `Role::Set` node holds an
    /// unstable `$ref` or any `$ref` is declared on only one side, signaling
    /// the caller to fall back to full `localize`.
    pub(crate) fn direct_self_edges(&self, value: &Value, out: &mut Vec<String>) -> bool {
        self.direct_self_edges_node(value, Role::Schema, out)
    }

    fn direct_self_edges_node(&self, value: &Value, role: Role, out: &mut Vec<String>) -> bool {
        match role {
            Role::Annotation => true,
            Role::Value | Role::Set => value_refs_all_stable(value, &self.unstable),
            Role::Container => match value {
                Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort_unstable();
                    keys.into_iter()
                        .all(|key| self.direct_self_edges_node(&map[key], Role::Schema, out))
                }
                Value::Array(items) => items
                    .iter()
                    .all(|item| self.direct_self_edges_node(item, Role::Schema, out)),
                _ => true,
            },
            Role::Schema => match value {
                Value::Object(map) => {
                    let mut skip_ref = false;
                    if let Some(name) = component_ref(map) {
                        let old_has = self.old.declares(&name);
                        let new_has = self.new.declares(&name);
                        if old_has != new_has {
                            return false;
                        }
                        if old_has {
                            if !self.is_stable(&name) {
                                out.push(name);
                            }
                            skip_ref = true;
                        }
                    }
                    let mut keys: Vec<&String> = map
                        .keys()
                        .filter(|key| !(skip_ref && *key == "$ref"))
                        .collect();
                    keys.sort_unstable();
                    keys.into_iter()
                        .all(|key| self.direct_self_edges_node(&map[key], role.child(key), out))
                }
                Value::Array(items) => {
                    let child = role.child("");
                    items
                        .iter()
                        .all(|item| self.direct_self_edges_node(item, child, out))
                }
                _ => true,
            },
        }
    }

    /// Rewrites two serialized schemas (`old` from the old document, `new`
    /// from the new one) for a comparison that treats references as edges.
    ///
    /// Walking both in parallel, wherever both sides hold a component `$ref`
    /// whose target its own document declares, the pair of target names is
    /// appended to `edges` and `$ref` is dropped from both sides; the caller
    /// compares the targets once per pair. Siblings other than annotations
    /// override the target in resolution, so they form an overlay: each such
    /// key (from either side) is compared here with its effective value (the
    /// sibling, else the target's own) and recorded as the edge's mask (see
    /// [`RefEdge`]); annotation siblings are compared as written. Where only
    /// one side holds a component `$ref` and the other is a plain object,
    /// that reference is expanded in place (as [`DocResolver::resolve`]
    /// would) and the walk continues into it, so a schema moving between
    /// inline and referenced form is compared field by field; the inline side
    /// shrinks at every step, so this terminates. Only schema positions of the
    /// grammar the severity table reads hold references; outside it (see
    /// [`Role`]) both sides are inlined in full and no edge is recorded (#186).
    /// Everything else, including subtrees present on one side only and
    /// references under annotation keywords, is kept as written. Key order is
    /// preserved, and a value without component refs is returned unchanged.
    ///
    /// A `required`/`enum` member is a value: the sets are kept as written,
    /// and for each member written the same on both sides that holds a
    /// reference, the two sides' inlined forms are compared inside the member
    /// and the changes appended to `members` (#186); comparing the returned
    /// values reports nothing there.
    pub(crate) fn localize_with_members(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        closed: &mut Vec<(String, FailClosed)>,
    ) -> (Value, Value) {
        self.localize_with(old, new, edges, members, closed, false)
    }

    /// [`Self::localize_with_members`] for the diff comparison: each
    /// both-sides reference keeps a constant `$ref` marker so the assertion
    /// class of the schema position that holds it sees a constraint, as the
    /// reference model's walker does (#167). The marker is identical on both
    /// sides, so it never reports a change.
    pub(crate) fn localize_for_diff(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        closed: &mut Vec<(String, FailClosed)>,
    ) -> (Value, Value) {
        self.localize_with(old, new, edges, members, closed, true)
    }

    fn localize_with(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        closed: &mut Vec<(String, FailClosed)>,
        mark_refs: bool,
    ) -> (Value, Value) {
        #[cfg(test)]
        self.walks.set(self.walks.get() + 1);
        let mut walk = LocalWalk {
            chain: Vec::new(),
            expansions: 0,
            closed,
            depth: 0,
            top: None,
            negated: false,
            edges,
            path: Vec::new(),
            members,
            mark_refs,
        };
        self.local(old, new, Role::Schema, &mut walk)
    }

    /// [`Self::localize_with_members`], for callers that only need the
    /// localized values.
    pub(crate) fn localize(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
    ) -> (Value, Value) {
        self.localize_with_members(old, new, edges, &mut Vec::new(), &mut Vec::new())
    }

    /// Two `required`/`enum` sets whose members are values (#186), returning
    /// the new set to compare. A member written the same on both sides that
    /// holds a reference is compared inside the member. A member only the old
    /// side writes is paired with the first unpaired member only the new side
    /// writes (both in the order of their key-sorted JSON text) when either
    /// holds a reference and both inline to equal JSON values (nothing dropped
    /// or sorted: a member is a value): the member was rewritten (retargeted to an
    /// identical component, inlined or extracted), which is one change of the
    /// member, and the new member is replaced by the old one in the returned
    /// set so that the set comparison does not report it added and removed.
    /// Every other member is left to the set comparison.
    fn set_members(&self, before: &[Value], after: &[Value], walk: &mut LocalWalk) -> Vec<Value> {
        // Sets without references (almost all) need none of this.
        if !(before.iter().any(contains_ref) || after.iter().any(contains_ref)) {
            return after.to_vec();
        }
        let pointer = pointer_of(&walk.path);
        let mut seen: Vec<&Value> = Vec::new();
        for member in before.iter().filter(|member| contains_ref(member)) {
            if seen
                .iter()
                .any(|seen_member| crate::diff::values_equal(seen_member, member))
                || !after
                    .iter()
                    .any(|other| crate::diff::values_equal(other, member))
            {
                continue;
            }
            seen.push(member);
            if self.values_equal(member, member) {
                continue;
            }
            let old = self.old.inline(member, &mut Vec::new());
            let new = self.new.inline(member, &mut Vec::new());
            diff_set_member(&pointer, member, &old, &new, walk.members);
        }

        fn only<'v>(these: &'v [Value], those: &[Value]) -> Vec<&'v Value> {
            let mut out: Vec<&Value> = Vec::new();
            for member in these {
                if !those
                    .iter()
                    .any(|other| crate::diff::values_equal(other, member))
                    && !out
                        .iter()
                        .any(|other| crate::diff::values_equal(other, member))
                {
                    out.push(member);
                }
            }
            out
        }
        // Paired in the order of their JSON text with sorted keys, so the
        // pairing does not depend on how either side orders its set.
        fn by_text(mut members: Vec<&Value>) -> Vec<&Value> {
            members.sort_by_cached_key(|member| sorted_text(member));
            members
        }
        let (old_only, new_only) = (by_text(only(before, after)), by_text(only(after, before)));
        // Members are values: compared as inlined JSON, with nothing dropped
        // or sorted (schema canonicalisation would drop `description` and
        // sort nested sets, which are part of a value).
        let new_inlined: Vec<Value> = new_only
            .iter()
            .map(|member| self.new.inline(member, &mut Vec::new()))
            .collect();
        let mut used = vec![false; new_only.len()];
        let mut rewritten: Vec<(&Value, &Value)> = Vec::new();
        for old in old_only {
            let old_inlined = self.old.inline(old, &mut Vec::new());
            let found = (0..new_only.len()).find(|&index| {
                !used[index]
                    && (contains_ref(old) || contains_ref(new_only[index]))
                    && crate::diff::values_equal(&new_inlined[index], &old_inlined)
            });
            if let Some(index) = found {
                used[index] = true;
                walk.members
                    .push(set_member_rewritten(&pointer, old, new_only[index]));
                rewritten.push((new_only[index], old));
            }
        }
        after
            .iter()
            .map(|member| {
                rewritten
                    .iter()
                    .find(|(new, _)| crate::diff::values_equal(new, member))
                    .map_or_else(|| member.clone(), |(_, old)| (*old).clone())
            })
            .collect()
    }

    fn local(&self, old: &Value, new: &Value, role: Role, walk: &mut LocalWalk) -> (Value, Value) {
        match role {
            Role::Annotation => return (old.clone(), new.clone()),
            Role::Set if old.is_array() && new.is_array() => {
                if self.values_equal(old, new) {
                    return (old.clone(), new.clone());
                }
                if let (Value::Array(before), Value::Array(after)) = (old, new) {
                    let after = self.set_members(before, after, walk);
                    return (old.clone(), Value::Array(after));
                }
                return (old.clone(), new.clone());
            }
            Role::Value | Role::Set => {
                // Equal values over unchanged components inline identically.
                if self.values_equal(old, new) {
                    return (old.clone(), new.clone());
                }
                return (
                    self.old.inline(old, &mut Vec::new()),
                    self.new.inline(new, &mut Vec::new()),
                );
            }
            Role::Schema | Role::Container => {}
        }
        match (old, new) {
            (Value::Object(before), Value::Object(after)) if role == Role::Container => {
                self.local_maps(before, after, role, walk)
            }
            (Value::Object(before), Value::Object(after)) => {
                // Only a reference whose own document declares its target is
                // a component reference; an undeclared one stays as written,
                // exactly as resolution leaves it.
                let old_ref = component_ref(before).filter(|name| self.old.declares(name));
                let new_ref = component_ref(after).filter(|name| self.new.declares(name));
                match (old_ref, new_ref) {
                    (Some(a), Some(b)) => {
                        // The overlay: keys beside `$ref` that override the
                        // target are compared here with their effective
                        // values (the sibling's, else the target's), and the
                        // edge masks them; annotation siblings stay as they
                        // are; `$ref` itself is the edge.
                        let mut mask: Vec<String> = overlay_keys(before)
                            .chain(overlay_keys(after))
                            .cloned()
                            .collect();
                        mask.sort();
                        mask.dedup();
                        let effective =
                            |map: &Map<String, Value>, doc: &DocResolver, target: &str| {
                                let mut out: Map<String, Value> = map
                                    .iter()
                                    .filter(|(key, _)| *key != "$ref")
                                    .map(|(key, value)| (key.clone(), value.clone()))
                                    .collect();
                                for key in &mask {
                                    if !out.contains_key(key)
                                        && let Some(value) = doc.resolved_key(target, key)
                                    {
                                        out.insert(key.clone(), value);
                                    }
                                }
                                out
                            };
                        let old_effective = effective(before, &self.old, &a);
                        let new_effective = effective(after, &self.new, &b);
                        let at = (walk.depth > 0).then(|| walk.top.clone()).flatten();
                        walk.edges.push(RefEdge {
                            names: (a, b),
                            at,
                            mask,
                            negated: walk.negated,
                        });
                        let (mut left, mut right) =
                            self.local_maps(&old_effective, &new_effective, role, walk);
                        if walk.mark_refs {
                            // Same on both sides: the key keeps the object
                            // asserting without ever reporting a change. It is
                            // added after the key walk, which cannot report it.
                            let marker = Value::String(String::new());
                            if let (Value::Object(left), Value::Object(right)) =
                                (&mut left, &mut right)
                            {
                                left.insert("$ref".to_string(), marker.clone());
                                right.insert("$ref".to_string(), marker);
                            }
                        }
                        (left, right)
                    }
                    // Refused past the cap or the budget (`spend`): compared
                    // as written, and changes there fail closed. Expanding a
                    // `definitions` entry kept as written (#188) fails closed
                    // beneath it too.
                    (Some(name), None) => {
                        if !walk.spend() {
                            walk.close(FailClosed::ExpansionCut);
                            return self.local_maps(before, after, role, walk);
                        }
                        if self.old.is_unparsed(&name) {
                            walk.close(FailClosed::UnparsedDefinition);
                        }
                        match self.old.merge_target(before) {
                            Some(expanded) => self.expanded(expanded, new.clone(), role, walk),
                            None => self.local_maps(before, after, role, walk),
                        }
                    }
                    (None, Some(name)) => {
                        if !walk.spend() {
                            walk.close(FailClosed::ExpansionCut);
                            return self.local_maps(before, after, role, walk);
                        }
                        if self.new.is_unparsed(&name) {
                            walk.close(FailClosed::UnparsedDefinition);
                        }
                        match self.new.merge_target(after) {
                            Some(expanded) => self.expanded(old.clone(), expanded, role, walk),
                            None => self.local_maps(before, after, role, walk),
                        }
                    }
                    (None, None) => self.local_maps(before, after, role, walk),
                }
            }
            (Value::Array(before), Value::Array(after)) => {
                let common = before.len().min(after.len());
                let child = role.child("");
                let (mut left, mut right) = (Vec::new(), Vec::new());
                walk.depth += 1;
                for index in 0..common {
                    walk.path.push(index.to_string());
                    let (a, b) = self.local(&before[index], &after[index], child, walk);
                    walk.path.pop();
                    left.push(a);
                    right.push(b);
                }
                walk.depth -= 1;
                left.extend(before[common..].iter().cloned());
                right.extend(after[common..].iter().cloned());
                (Value::Array(left), Value::Array(right))
            }
            _ => (old.clone(), new.clone()),
        }
    }

    /// Continues after a one-sided expansion produced `(old, new)` (#187).
    /// The walk is a function of the pair it compares, so a pair already on
    /// the chain repeats: deeper down, the rest repeats periodically and
    /// nothing more is reported (both sides come back equal); at the same
    /// path it is an alias loop (`X = {"$ref": X, ...}`) that expansion
    /// makes no progress on, whose value is the fixpoint, the merged
    /// siblings without `$ref`. Cutting on a component *name* instead
    /// compared a literal `$ref` with the other side's expansion, hiding
    /// changes beneath it and inventing some for a recursive component
    /// unrolled inline.
    fn expanded(&self, old: Value, new: Value, role: Role, walk: &mut LocalWalk) -> (Value, Value) {
        let seen = walk
            .chain
            .iter()
            .rposition(|entry| *entry.old == old && *entry.new == new);
        match seen {
            None => {
                let (old, new) = (Rc::new(old), Rc::new(new));
                walk.chain.push(Expansion {
                    path: walk.path.clone(),
                    old: Rc::clone(&old),
                    new: Rc::clone(&new),
                });
                let out = self.local(&old, &new, role, walk);
                walk.chain.pop();
                out
            }
            Some(index) if walk.chain[index].path == walk.path => {
                let fixpoint = |map: &Value, doc: &DocResolver| -> Map<String, Value> {
                    let Value::Object(map) = map else {
                        return Map::new();
                    };
                    let declared = component_ref(map).is_some_and(|name| doc.declares(&name));
                    map.iter()
                        .filter(|(key, _)| !declared || *key != "$ref")
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                };
                let (before, after) = (fixpoint(&old, &self.old), fixpoint(&new, &self.new));
                self.local_maps(&before, &after, role, walk)
            }
            Some(_) => (Value::Null, Value::Null),
        }
    }

    fn local_maps(
        &self,
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        role: Role,
        walk: &mut LocalWalk,
    ) -> (Value, Value) {
        // Shared keys are walked in key order, whatever order either side
        // writes them in: the expansion budget is spent in walk order, and
        // the reference model walks the same way. The results keep each
        // side's own key order.
        let mut keys: Vec<&String> = before
            .keys()
            .filter(|key| after.contains_key(*key))
            .collect();
        keys.sort_unstable();
        let mut walked: HashMap<&str, (Value, Value)> = HashMap::with_capacity(keys.len());
        let outer_top = walk.top.clone();
        for key in keys {
            let (old_child, new_child) = (&before[key.as_str()], &after[key.as_str()]);
            if walk.depth == 0 {
                walk.top = Some(key.clone());
            }
            // The same grammar `under_not` walks: a `not` keyword of a schema
            // object (never a property named `not`).
            let outer_negated = walk.negated;
            walk.negated |= role == Role::Schema && key == "not";
            walk.depth += 1;
            walk.path.push(key.clone());
            let pair = self.local(old_child, new_child, role.child(key), walk);
            walk.path.pop();
            walk.depth -= 1;
            walk.negated = outer_negated;
            walked.insert(key.as_str(), pair);
        }
        walk.top = outer_top;
        let mut shared: HashMap<&str, Value> = HashMap::with_capacity(walked.len());
        let mut left = Map::new();
        for (key, old_child) in before {
            match walked.remove(key.as_str()) {
                Some((a, b)) => {
                    left.insert(key.clone(), a);
                    shared.insert(key.as_str(), b);
                }
                None => {
                    left.insert(key.clone(), old_child.clone());
                }
            }
        }
        let right = after
            .iter()
            .map(|(key, new_child)| {
                let value = shared
                    .remove(key.as_str())
                    .unwrap_or_else(|| new_child.clone());
                (key.clone(), value)
            })
            .collect();
        (Value::Object(left), Value::Object(right))
    }
}
