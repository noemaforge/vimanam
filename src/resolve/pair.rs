//! `PairResolver`: an old and a new document, and the reference-edge walk that
//! turns positions where both sides reference a component into edges.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[cfg(test)]
use indexmap::IndexMap;

use serde_json::{Map, Value};

use crate::diff::align::{Members, Place, align_collapsed, aligned_members, paired_lists};
use crate::diff::bounds::{
    End, InForce, KEYWORDS, Laid, Move, disagree, is_bound, moves_of, note, unreported,
};
use crate::diff::{
    FailClosed, ValueChange, ValueChangeKind, diff_set_member, pointer_of, set_member_rewritten,
};
use crate::models::{ApiDocumentation, Schema};
use crate::utils::{KeywordForm, canonicalize_keyword};

use super::certify::{Certificates, says_the_same};
use super::doc::{DocResolver, OpenEnds, Reading, same_left_places};
use super::inspect::{
    collect_refs, collect_schema_refs, contains_ref, schema_json, schema_refs_all_stable,
    schemas_identical, sorted_text, value_refs_all_stable,
};
use super::overlay::{Overlays, Reference};
use super::refname::{Role, component_ref, excludes_null, is_idle, overlay_keys, reference_name};
use super::walk::{DiffInlined, Expansion, LocalWalk, Regions, RootUnion};

/// One end of a bound where two references have siblings.
struct BoundPair {
    end: End,
    old: Map<String, Value>,
    new: Map<String, Value>,
    /// Whether these say all that a change of the targets' own keywords does.
    hides_target: bool,
    /// Whether it depends on how the siblings are read what became of the end.
    is_open: bool,
}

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
    /// What is certain to be the same once inlined.
    certificates: Certificates,
    /// What the siblings of references replace.
    overlays: Overlays,
    /// What [`Self::localize_for_deprecations`] has inlined: the deprecation pass has a
    /// limit like the comparison's, and one of its own, since what it finds must
    /// not depend on how much the comparison had to do.
    cuts_inlined: DiffInlined,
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
            certificates: Certificates::default(),
            overlays: Overlays::default(),
            cuts_inlined: DiffInlined::default(),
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
    /// A sibling bound still constrains a union when both it and the target's
    /// bound must remain visible (for instance, two different patterns).
    pub(crate) visible_bound: bool,
    /// Whether the reference sits at or beneath a `not` keyword of the
    /// walked schema. `not` reverses every compatibility direction, so a
    /// change reached through it is Review, as one written under it is.
    pub(crate) negated: bool,
    /// Whether the reference is in a member of a `oneOf` that may match a value
    /// another member matches too, on either side. `oneOf` refuses such a value,
    /// so a change that only widens or narrows the target may do the opposite to
    /// the schema that holds the `oneOf` (`Evidence::may_overlap`).
    pub(crate) may_overlap: bool,
    /// Whether siblings of this reference, or of one above it in the walked schema,
    /// replace something else that their target says, so that a change of it may be
    /// hidden here (`Evidence::siblings_unclear`).
    pub(crate) siblings_unclear: bool,
    /// What the walk did with the walked schema itself: if it was compared as one
    /// member of a union, a mask that constrains anything on the way into it
    /// hides this reference (`RespelledRule::Collapsed`), and where that was
    /// refused, only such a mask shows it.
    pub(crate) root: RootUnion,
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
    #[cfg(test)]
    pub(crate) fn localize_with_members(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        closed: &mut Vec<(String, FailClosed)>,
    ) -> (Value, Value) {
        let (mut root, mut regions) = (RootUnion::default(), Regions::default());
        let regions_of = &mut regions;
        let pair = self.localize_with(old, new, edges, members, regions_of, None, None, &mut root);
        closed.append(&mut regions.closed);
        pair
    }

    /// [`Self::localize_with_members`] for the diff comparison: each
    /// both-sides reference keeps a constant `$ref` marker so the assertion
    /// class of the schema position that holds it sees a constraint, as the
    /// reference model's walker does (#167). The marker is identical on both
    /// sides, so it never reports a change. `inlined` counts what all the walks
    /// of one diff inline ([`super::DIFF_INLINE_LIMIT`]). `root` says whether the
    /// walked schema may be compared with one member of a union, and whether it
    /// was.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn localize_for_diff(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        regions: &mut Regions,
        inlined: &DiffInlined,
        root: &mut RootUnion,
    ) -> (Value, Value) {
        self.localize_with(old, new, edges, members, regions, Some(inlined), None, root)
    }

    #[allow(clippy::too_many_arguments)]
    fn localize_with(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        members: &mut Vec<ValueChange>,
        regions: &mut Regions,
        diff_inlined: Option<&DiffInlined>,
        deprecations: Option<fn(&str) -> bool>,
        root: &mut RootUnion,
    ) -> (Value, Value) {
        #[cfg(test)]
        self.walks.set(self.walks.get() + 1);
        let mut walk = LocalWalk {
            chain: Vec::new(),
            used: 0,
            regions,
            depth: 0,
            top: None,
            negated: false,
            edges,
            path: Vec::new(),
            members,
            mark_refs: diff_inlined.is_some() && deprecations.is_none(),
            deprecations,
            diff_inlined,
            shown: 0,
            unread: false,
            shown_expanding: 0,
            as_written: false,
            may_overlap: false,
            siblings_unclear: false,
            written: None,
            root: *root,
            filled: false,
        };
        let pair = self.local(old, new, Role::Schema, &mut walk);
        *root = walk.root;
        pair
    }

    /// [`Self::localize_with_members`], for tests that only need the localized
    /// values.
    #[cfg(test)]
    pub(crate) fn localize(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
    ) -> (Value, Value) {
        self.localize_with_members(old, new, edges, &mut Vec::new(), &mut Vec::new())
    }

    /// The localized values for a caller that looks for changed `deprecated`
    /// keywords, and the positions that were not compared although such a change
    /// may be behind them. `holds_schemas` says whether a schema can be at or
    /// just beneath a pointer; elsewhere the keyword means nothing. Only
    /// `deprecated` keywords count in the returned values: a position where they
    /// are certain to be the same is left as written.
    pub(crate) fn localize_for_deprecations(
        &self,
        old: &Value,
        new: &Value,
        edges: &mut Vec<RefEdge>,
        holds_schemas: fn(&str) -> bool,
    ) -> (Value, Value, Vec<ValueChange>) {
        let (mut members, mut regions) = (Vec::new(), Regions::default());
        let (old, new) = self.localize_with(
            old,
            new,
            edges,
            &mut members,
            &mut regions,
            Some(&self.cuts_inlined),
            Some(holds_schemas),
            &mut RootUnion::default(),
        );
        (old, new, members)
    }

    /// What the walks of [`Self::localize_for_deprecations`] have inlined, and
    /// what the caller says it keeps of them.
    pub(crate) fn cuts_inlined(&self) -> &DiffInlined {
        &self.cuts_inlined
    }

    /// Whether `old` and `new` are certain not to differ in a `deprecated`
    /// keyword once inlined, as values of the keyword `key`.
    fn same_deprecations(&self, key: &str, old: &Value, new: &Value) -> bool {
        self.certificates
            .certify_deprecations((&self.old, &self.new), key, old, new)
    }

    /// Notes that the two sides are compared as written from here on. The diff
    /// reports what is written differently, and that fails closed; a walk that
    /// looks for deprecations has nothing to see it by, so the position itself
    /// is reported.
    fn refuse(&self, old: &Map<String, Value>, new: &Map<String, Value>, walk: &mut LocalWalk) {
        walk.close(FailClosed::ExpansionCut);
        if walk.deprecations.is_none() {
            return;
        }
        let (old, new) = (Value::Object(old.clone()), Value::Object(new.clone()));
        if !self.same_deprecations("", &old, &new) {
            walk.members.push(ValueChange::new(
                pointer_of(&walk.path),
                ValueChangeKind::Changed { old, new },
            ));
        }
    }

    /// Two `required`/`enum` sets whose members are values (#186), returning
    /// the new set to compare. A member written the same on both sides that
    /// holds a reference is compared inside the member. A member only the old
    /// side writes is paired with the first unpaired member only the new side
    /// writes (both in the order of their key-sorted JSON text) when either
    /// holds a reference and both inline to equal JSON values (nothing dropped
    /// or sorted: a member is a value) whose references left in place stand for
    /// the same places: the member was rewritten (retargeted to an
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
        // Paired, and inlined, in the order of their JSON text with sorted
        // keys, so neither the pairing nor where the budget runs out depends
        // on how either side orders its set.
        fn by_text(mut members: Vec<&Value>) -> Vec<&Value> {
            members.sort_by_cached_key(|member| sorted_text(member));
            members
        }
        let mut seen: Vec<&Value> = Vec::new();
        // Reported in the order the old set is written in.
        let mut changes: Vec<(usize, Vec<ValueChange>)> = Vec::new();
        for member in by_text(
            before
                .iter()
                .filter(|member| contains_ref(member))
                .collect(),
        ) {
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
            if self.equal_once_inlined("", member, member) {
                continue;
            }
            let outer = std::mem::take(walk.members);
            if let Some((old, new)) = self.inline_pair("", member, member, walk) {
                diff_set_member(&pointer, member, &old, &new, walk.members);
            } else {
                walk.cut(set_member_rewritten(&pointer, member, member));
            }
            let written = before.iter().position(|other| std::ptr::eq(other, member));
            let found = std::mem::replace(walk.members, outer);
            changes.push((written.unwrap_or(before.len()), found));
        }
        changes.sort_by_key(|(written, _)| *written);
        let changes = changes.into_iter().flat_map(|(_, found)| found);
        walk.members.extend(changes);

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
        let (old_only, new_only) = (by_text(only(before, after)), by_text(only(after, before)));
        // Members are values: compared as inlined JSON, with nothing dropped
        // or sorted (schema canonicalisation would drop `description` and
        // sort nested sets, which are part of a value).
        // One too large to inline (`None`) is paired with nothing, and so
        // reported added or removed.
        if old_only.is_empty() || new_only.is_empty() {
            return after.to_vec();
        }
        let mut inline = |doc: &DocResolver, member: &Value| {
            if !contains_ref(member) {
                return Some(member.clone());
            }
            walk.inline(Reading::Data, [(doc, member)])
                .map(|[inlined]| inlined)
        };
        let new_inlined: Vec<Option<Value>> = new_only
            .iter()
            .map(|member| inline(&self.new, member))
            .collect();
        let old_inlined: Vec<Option<Value>> = old_only
            .iter()
            .map(|member| inline(&self.old, member))
            .collect();
        // Where the references left in them stand for, once two are equal.
        let new_places: Vec<OnceCell<Option<Value>>> = vec![OnceCell::new(); new_only.len()];
        let mut used = vec![false; new_only.len()];
        let mut rewritten: Vec<(&Value, &Value)> = Vec::new();
        for (old, old_inlined) in old_only.into_iter().zip(old_inlined) {
            let old_places = OnceCell::new();
            let same_places = |index: usize| {
                let old =
                    old_places.get_or_init(|| self.old.places(old, Reading::Data, "old", false));
                let new = new_places[index].get_or_init(|| {
                    let new = new_only[index];
                    self.new.places(new, Reading::Data, "new", false)
                });
                matches!((old, new), (Some(old), Some(new)) if crate::diff::values_equal(old, new))
            };
            let found = (0..new_only.len()).find(|&index| {
                !used[index]
                    && (contains_ref(old) || contains_ref(new_only[index]))
                    && matches!((&new_inlined[index], &old_inlined), (Some(new), Some(old))
                        if crate::diff::values_equal(new, old))
                    && same_places(index)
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

    /// Two values outside the schema grammar, each with its references
    /// replaced by their targets (`opaquePair` in RefDiff.lean). When that
    /// says nothing ([`Self::inline_pair`]), the position is reported in one change
    /// that fails closed instead, unless the two are provably the same.
    fn outside_grammar(&self, old: &Value, new: &Value, walk: &mut LocalWalk) -> (Value, Value) {
        let as_written = || (old.clone(), new.clone());
        if !contains_ref(old) && !contains_ref(new) {
            return as_written();
        }
        let sides = |old, new| [(&self.old, old), (&self.new, new)];
        let keyword = walk.path.last().map_or("", String::as_str);
        // Looking for deprecations: data has none, and most schemas neither.
        if let Some(holds_schemas) = walk.deprecations
            && (!holds_schemas(&pointer_of(&walk.path))
                || self.same_deprecations(keyword, old, new))
        {
            return as_written();
        }
        // The diff drops annotations before it compares, so they must not
        // count, nor make the two sides look different.
        let key = match walk.path.last() {
            Some(key) if !walk.as_written => key.clone(),
            _ => String::new(),
        };
        let key = key.as_str();
        if walk.unread {
            return walk
                .inline_shown(Reading::of(key), sides(old, new))
                .map_or_else(as_written, |[old, new]| (old, new));
        }
        let (mut before, mut after) = as_written();
        if walk.mark_refs {
            canonicalize_keyword(key, &mut before);
            canonicalize_keyword(key, &mut after);
        }
        if !contains_ref(&before) && !contains_ref(&after) {
            return (before, after);
        }
        if walk.mark_refs && self.equal_once_inlined(key, &before, &after) {
            return (before.clone(), before);
        }
        if let Some(pair) = self.inline_pair(key, &before, &after, walk) {
            return pair;
        }
        walk.cut(ValueChange::new(
            pointer_of(&walk.path),
            ValueChangeKind::Changed {
                old: before.clone(),
                new: after,
            },
        ));
        (before.clone(), before)
    }

    /// Two values of the keyword `key` (`""`: plain data) inlined for their
    /// documents, to be compared, or `None` when they cannot be: that takes too
    /// much ([`LocalWalk::inline`]), or they come out equal only because
    /// references were left in place that stand for different places.
    #[inline(never)]
    fn inline_pair(
        &self,
        key: &str,
        old: &Value,
        new: &Value,
        walk: &mut LocalWalk,
    ) -> Option<(Value, Value)> {
        let mark_refs = walk.mark_refs;
        let canonical = |mut value: Value| {
            if mark_refs {
                canonicalize_keyword(key, &mut value);
            }
            value
        };
        let reading = Reading::of(key);
        let [before, after] = walk
            .inline(reading, [(&self.old, old), (&self.new, new)])?
            .map(canonical);
        if walk.deprecations.is_some() {
            // Something else may differ, which this walk does not report.
            if says_the_same(key, &before, &after) {
                let old = self.old.places(old, reading, "old", true)?;
                let new = self.new.places(new, reading, "new", true)?;
                if !same_left_places(&old, &new) {
                    return None;
                }
            }
        } else if crate::diff::values_equal(&before, &after) {
            // `samePlaces` in RefDiffInline.lean.
            let old = canonical(self.old.places(old, reading, "old", false)?);
            let new = canonical(self.new.places(new, reading, "new", false)?);
            if !crate::diff::values_equal(&old, &new) {
                return None;
            }
        }
        Some((before, after))
    }

    /// Whether two values of the keyword `key` (`""`: plain data), already
    /// canonicalised, are certain to be the same once inlined. Unlike
    /// [`Self::values_equal`] it looks past annotations.
    fn equal_once_inlined(&self, key: &str, old: &Value, new: &Value) -> bool {
        self.certificates
            .certify((&self.old, &self.new), key, old, new)
    }

    fn local(&self, old: &Value, new: &Value, role: Role, walk: &mut LocalWalk) -> (Value, Value) {
        if role != Role::Container {
            return self.local_node(old, new, role, walk);
        }
        let outer = walk.as_written;
        let keyword = walk.path.last().map_or("", String::as_str);
        walk.as_written |= !KeywordForm::reaches_into(keyword, old);
        let pair = self.local_node(old, new, role, walk);
        walk.as_written = outer;
        pair
    }

    fn local_node(
        &self,
        old: &Value,
        new: &Value,
        role: Role,
        walk: &mut LocalWalk,
    ) -> (Value, Value) {
        match role {
            Role::Annotation => return (old.clone(), new.clone()),
            Role::Set if old.is_array() && new.is_array() => {
                // Members are data, which no `deprecated` keyword is in.
                if self.values_equal(old, new) || walk.deprecations.is_some() {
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
                return self.outside_grammar(old, new, walk);
            }
            Role::Schema | Role::Container => {}
        }
        let written = walk.written.take();
        match (old, new) {
            (Value::Object(before), Value::Object(after)) if role == Role::Container => {
                self.local_maps(before, after, role, walk)
            }
            (Value::Object(before), Value::Object(after)) => {
                if let Some(pair) = self.local_collapsed(before, after, walk) {
                    return pair;
                }
                // Only a reference whose own document declares its target is
                // a component reference; an undeclared one stays as written,
                // exactly as resolution leaves it.
                let old_ref = component_ref(before).filter(|name| self.old.declares(name));
                let new_ref = component_ref(after).filter(|name| self.new.declares(name));
                // The comparison stops at a pair with a side that accepts
                // nothing, so what is beneath is at most shown.
                let outer_unread = walk.unread;
                // A one-sided reference is expanded first, and counted, whatever
                // it meets.
                if old_ref.is_some() == new_ref.is_some() {
                    walk.enter_pair(before, after);
                }
                let pair = match (old_ref, new_ref) {
                    (Some(a), Some(b)) => self.local_references((a, before), (b, after), walk),
                    (Some(name), None) => {
                        let unparsed = self.old.is_unparsed(&name);
                        self.local_one_sided(before, after, unparsed, walk, |walk| {
                            let mut open = OpenEnds::default();
                            let expanded = self.old.merge_target(before, after, true, &mut open)?;
                            let outer = self.enter_expanded(0, &name, before, after, &open, walk);
                            walk.written = first_written(written, walk.written.take());
                            let pair = self.expanded(expanded, new.clone(), role, walk);
                            walk.siblings_unclear = outer;
                            walk.written = None;
                            Some(pair)
                        })
                    }
                    (None, Some(name)) => {
                        let unparsed = self.new.is_unparsed(&name);
                        self.local_one_sided(before, after, unparsed, walk, |walk| {
                            let mut open = OpenEnds::default();
                            let expanded =
                                self.new.merge_target(after, before, false, &mut open)?;
                            let outer = self.enter_expanded(1, &name, after, before, &open, walk);
                            walk.written = first_written(written, walk.written.take());
                            let pair = self.expanded(old.clone(), expanded, role, walk);
                            walk.siblings_unclear = outer;
                            walk.written = None;
                            Some(pair)
                        })
                    }
                    (None, None) => {
                        if let Some(written) = written {
                            keep_written(&written, before, after, walk);
                        }
                        self.local_maps(before, after, role, walk)
                    }
                };
                walk.unread = outer_unread;
                pair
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
            // `true` is `{}`, but it is not compared with the target.
            (Value::Object(before), Value::Bool(true)) if role == Role::Schema => {
                (Value::Object(self.old.as_read(before)), new.clone())
            }
            (Value::Bool(true), Value::Object(after)) if role == Role::Schema => {
                (old.clone(), Value::Object(self.new.as_read(after)))
            }
            _ => (old.clone(), new.clone()),
        }
    }

    /// A schema and a union it became one member of, or was one member of,
    /// compared as that member (#281). `None` when the two are not such a pair, or
    /// are not compared at all.
    #[inline(never)]
    fn local_collapsed(
        &self,
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        walk: &mut LocalWalk,
    ) -> Option<(Value, Value)> {
        let at_root = walk.path.is_empty();
        if walk.unread || (at_root && walk.root == RootUnion::Refused) {
            return None;
        }
        let (before, after) = align_collapsed(before, after, (&self.old, &self.new))?;
        if at_root {
            walk.root = RootUnion::Collapsed;
        }
        Some(self.local_maps(&before, &after, Role::Schema, walk))
    }

    /// The members of a list that were paired, each pair compared as one schema.
    /// A member of one side is kept as written.
    #[inline(never)]
    fn local_aligned(&self, members: &Members, walk: &mut LocalWalk) -> (Value, Value) {
        let (mut left, mut right) = (Map::new(), Map::new());
        for (member, before, after) in members {
            let key = member.key();
            let (Some(before), Some(after)) = (before, after) else {
                for (side, value) in [(&mut left, before), (&mut right, after)] {
                    if let Some(value) = value {
                        side.insert(key.clone(), Value::clone(value));
                    }
                }
                continue;
            };
            // Changes are at the member, or at the schema itself.
            let whole = member.place == Place::Whole;
            let keyword = if whole { walk.path.pop() } else { None };
            walk.path
                .extend(member.index().map(|index| index.to_string()));
            let outer = walk.may_overlap;
            walk.may_overlap |= member.may_overlap;
            walk.depth += 1;
            let pair = self.local(before, after, Role::Schema, walk);
            walk.depth -= 1;
            walk.may_overlap = outer;
            if !whole {
                walk.path.pop();
            }
            walk.path.extend(keyword);
            left.insert(key.clone(), pair.0);
            right.insert(key, pair.1);
        }
        (Value::Object(left), Value::Object(right))
    }

    /// Notes what the reference `map` to `name`, on the old side (0) or the new one, leaves
    /// open where it meets the inline schema `other`: the bounds of the `open` ends, or, where a
    /// sibling replaces something else that the target says, everything there. Returns what
    /// `siblings_unclear` was.
    #[inline(never)]
    fn enter_expanded(
        &self,
        side: usize,
        name: &str,
        map: &Map<String, Value>,
        other: &Map<String, Value>,
        open: &OpenEnds,
        walk: &mut LocalWalk,
    ) -> bool {
        let outer = walk.siblings_unclear;
        if walk.deprecations.is_some() {
            return outer;
        }
        for &end in &open.unclear {
            walk.leave_end_open(end);
        }
        let doc = if side == 0 { &self.old } else { &self.new };
        let reference = Reference {
            side,
            doc,
            name,
            map,
        };
        let ends: Vec<End> = if self.overlays.is_unclear(reference) {
            walk.leave_open();
            End::all().collect()
        } else {
            open.silent.clone()
        };
        if !ends.is_empty() {
            let keys = || ends.iter().flat_map(|end| end.keywords()).copied();
            let beside = doc.written_bounds(name, map, keys());
            let of_other = keys().filter_map(|key| {
                let value = other.get(key)?;
                Some((key.to_string(), value.clone()))
            });
            let of_other = of_other.collect();
            walk.written = Some(if side == 0 {
                [beside, of_other]
            } else {
                [of_other, beside]
            });
        }
        outer
    }

    /// A reference that meets an inline object, replaced by its target
    /// (`expand`). Refused past the cap or the budget ([`LocalWalk::spend`]), the
    /// two are compared as written, and changes there fail closed. Expanding a
    /// `definitions` entry kept as written (#188) fails closed beneath it too.
    #[inline(never)]
    fn local_one_sided(
        &self,
        before: &Map<String, Value>,
        after: &Map<String, Value>,
        unparsed: bool,
        walk: &mut LocalWalk,
        expand: impl FnOnce(&mut LocalWalk) -> Option<(Value, Value)>,
    ) -> (Value, Value) {
        if !walk.spend() {
            self.refuse(before, after, walk);
            walk.enter_pair(before, after);
            return self.local_maps(before, after, Role::Schema, walk);
        }
        if unparsed {
            walk.close(FailClosed::UnparsedDefinition);
        }
        match expand(walk) {
            Some(pair) => pair,
            None => {
                walk.enter_pair(before, after);
                self.local_maps(before, after, Role::Schema, walk)
            }
        }
    }

    /// Two references to declared components: an edge, and what their siblings
    /// say (`go` in RefDiffWalk.lean).
    #[inline(never)]
    fn local_references(
        &self,
        (old_name, before): (String, &Map<String, Value>),
        (new_name, after): (String, &Map<String, Value>),
        walk: &mut LocalWalk,
    ) -> (Value, Value) {
        fn is_object(value: &Value, map: &Map<String, Value>) -> bool {
            value.as_object() == Some(map)
        }
        // The overlay: keys beside `$ref` that override the
        // target are compared here with their effective
        // values (the sibling's, else the target's), and the
        // edge masks them; annotation siblings stay as they
        // are; `$ref` itself is the edge. Of a bound the stricter
        // one is in force, so the keywords of one end go together.
        let mut mask: Vec<String> = overlay_keys(before)
            .chain(overlay_keys(after))
            .cloned()
            .collect();
        let ends: Vec<End> = End::all()
            .filter(|end| end.is_in(before) || end.is_in(after))
            .collect();
        mask.extend(
            ends.iter()
                .flat_map(|end| end.keywords())
                .map(|key| key.to_string()),
        );
        mask.sort();
        mask.dedup();
        // Beneath a pair that took a keyword from a target, two
        // overlays can hand each other's targets back for ever.
        // So there a pair counts as an expansion does: met again
        // it repeats, and once refused its siblings are compared
        // as written, closed, and hide nothing of the targets.
        let nested = walk.filled && !mask.is_empty();
        let at = (walk.depth > 0).then(|| walk.top.clone()).flatten();
        let repeats = nested
            && walk
                .chain
                .iter()
                .any(|entry| is_object(&entry.old, before) && is_object(&entry.new, after));
        let refused = nested && !repeats && !walk.spend();
        let bounds = if refused {
            Vec::new()
        } else {
            self.bounds_in_force(&ends, (&old_name, before), (&new_name, after))
        };
        let unclear = !mask.is_empty()
            && !refused
            && walk.deprecations.is_none()
            && self.overlays.are_unclear(
                Reference {
                    side: 0,
                    doc: &self.old,
                    name: &old_name,
                    map: before,
                },
                Reference {
                    side: 1,
                    doc: &self.new,
                    name: &new_name,
                    map: after,
                },
            );
        let outer_unclear = walk.siblings_unclear;
        if unclear {
            walk.leave_open();
        }
        for bound in bounds.iter().filter(|bound| bound.is_open) {
            walk.leave_end_open(bound.end);
        }
        let hides = |key: &String| {
            let mut shown = bounds.iter().filter(|bound| !bound.hides_target);
            !shown.any(|bound| bound.end.keywords().contains(&key.as_str()))
        };
        walk.edges.push(RefEdge {
            names: (old_name.clone(), new_name.clone()),
            at,
            visible_bound: !refused && bounds.iter().any(|bound| !bound.hides_target),
            mask: if refused {
                Vec::new()
            } else {
                mask.iter().filter(|key| hides(key)).cloned().collect()
            },
            negated: walk.negated,
            may_overlap: walk.may_overlap,
            siblings_unclear: walk.siblings_unclear,
            root: walk.root,
        });
        if repeats {
            walk.siblings_unclear = outer_unclear;
            return (Value::Null, Value::Null);
        }
        if refused {
            self.refuse(before, after, walk);
        }
        let mut fills = false;
        let mut effective = |map: &Map<String, Value>, doc: &DocResolver, target: &str| {
            let mut out: Map<String, Value> = map
                .iter()
                .filter(|(key, _)| *key != "$ref" && !is_idle(map, key))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            for key in &mask {
                if !refused
                    && !is_bound(key)
                    && !out.contains_key(key)
                    && let Some(value) = doc.resolved_key(target, key)
                {
                    fills = true;
                    out.insert(key.clone(), value);
                }
            }
            out
        };
        let mut old_effective = effective(before, &self.old, &old_name);
        let mut new_effective = effective(after, &self.new, &new_name);
        for bound in bounds {
            for (side, keywords) in [
                (&mut old_effective, bound.old),
                (&mut new_effective, bound.new),
            ] {
                side.retain(|key, _| !bound.end.keywords().contains(&key.as_str()));
                side.extend(keywords);
            }
        }
        if !refused {
            self.take_null_away(
                (&old_name, before),
                (&new_name, after),
                [&mut old_effective, &mut new_effective],
            );
        }
        // Same on both sides, so it is never a change. It keeps the object
        // asserting, and tells what reads it that more is said elsewhere.
        let differs = |key: &&str| old_effective.get(*key) != new_effective.get(*key);
        let marker = if !refused && KEYWORDS.iter().any(differs) {
            let (old, new) = (self.old.bounds_of(&old_name), self.new.bounds_of(&new_name));
            note(
                Laid {
                    siblings: &old_effective,
                    target: &old.beside,
                },
                Laid {
                    siblings: &new_effective,
                    target: &new.beside,
                },
            )
        } else {
            String::new()
        };
        for side in [&mut old_effective, &mut new_effective] {
            side.insert("$ref".to_string(), Value::String(marker.clone()));
        }
        if unclear && !ends.is_empty() {
            let keys = || ends.iter().flat_map(|end| end.keywords()).copied();
            let written = [
                self.old.written_bounds(&old_name, before, keys()),
                self.new.written_bounds(&new_name, after, keys()),
            ];
            keep_written(&written, &old_effective, &new_effective, walk);
        }
        let outer_filled = walk.filled;
        walk.filled |= fills;
        if nested {
            walk.chain.push(Expansion {
                path: walk.path.clone(),
                old: Rc::new(Value::Object(before.clone())),
                new: Rc::new(Value::Object(after.clone())),
            });
        }
        let (mut left, mut right) =
            self.local_maps(&old_effective, &new_effective, Role::Schema, walk);
        if nested {
            walk.chain.pop();
        }
        walk.filled = outer_filled;
        walk.siblings_unclear = outer_unclear;
        if !walk.mark_refs {
            for side in [&mut left, &mut right] {
                if let Value::Object(side) = side {
                    side.shift_remove("$ref");
                }
            }
        }
        (left, right)
    }

    /// The `ends` that the siblings of two references write a keyword of, as they are in
    /// force on each side ([`InForce::with_siblings`]). Nothing of the targets' own is said by them if
    /// the edge hides it (`boundPair` in RefDiffBounds.lean).
    #[inline(never)]
    fn bounds_in_force(
        &self,
        ends: &[End],
        (old_name, before): (&str, &Map<String, Value>),
        (new_name, after): (&str, &Map<String, Value>),
    ) -> Vec<BoundPair> {
        if ends.is_empty() {
            return Vec::new();
        }
        let (old_bounds, new_bounds) = (self.old.bounds_of(old_name), self.new.bounds_of(new_name));
        let siblings_apply = self.old.siblings_apply && self.new.siblings_apply;
        ends.iter()
            .map(|&end| {
                let (old_target, new_target) = (old_bounds.at(end), new_bounds.at(end));
                let old = old_target.with_siblings(end, before);
                let new = new_target.with_siblings(end, after);
                // Where the siblings are ignored, what became of the targets is what
                // counts, and the worse of the two verdicts is the one to show.
                let as_ignored = || {
                    let [of_targets, _] = moves_of(end, &old_target.keywords, &new_target.keywords);
                    !old_bounds.is_chain
                        && !new_bounds.is_chain
                        && (of_targets == Move::Same
                            || moves_of(end, &old.keywords, &new.keywords) == [of_targets; 2])
                };
                // A keyword of a sibling may say something of the target's or nothing. If
                // only the latter shows a change of the siblings, it is that one.
                let laid = moves_of(end, &old.keywords, &new.keywords);
                let apart = moves_of(end, old.apart(), new.apart());
                let is_sibling = |key: &&str| before.get(*key) != after.get(*key);
                let agree = apart == laid;
                let as_apart =
                    !agree && laid == [Move::Same; 2] && end.keywords().iter().any(is_sibling);
                let keywords = |found: InForce| match found.apart {
                    Some(apart) if as_apart => apart,
                    _ => found.keywords,
                };
                BoundPair {
                    end,
                    is_open: disagree(laid, apart),
                    // Where both readings agree, one record says it all.
                    hides_target: [old_target, new_target].iter().all(|side| side.is_all)
                        && [&old, &new]
                            .iter()
                            .all(|side| side.is_all || side.apart.is_some())
                        && agree
                        && (siblings_apply || as_ignored()),
                    old: keywords(old),
                    new: keywords(new),
                }
            })
            .collect()
    }

    /// Where one of two references has a `type` beside it that takes the `null` of its
    /// target away ([`excludes_null`]) and the other side accepts it, writes that into the
    /// `sides` that are compared. The edge hides nothing of it, since OpenAPI 3.0 does not
    /// say that the siblings hold.
    #[inline(never)]
    fn take_null_away(
        &self,
        (old_name, before): (&str, &Map<String, Value>),
        (new_name, after): (&str, &Map<String, Value>),
        sides: [&mut Map<String, Value>; 2],
    ) {
        let excluded = [excludes_null(before), excludes_null(after)];
        if excluded == [false; 2] {
            return;
        }
        let accepts =
            |doc: &DocResolver, name| doc.resolved_key(name, "nullable") == Some(Value::Bool(true));
        let accepted = [accepts(&self.old, old_name), accepts(&self.new, new_name)];
        for (index, side) in sides.into_iter().enumerate() {
            if excluded[index] {
                side.shift_remove("nullable");
            } else if accepted == [true; 2] {
                side.insert("nullable".to_string(), Value::Bool(true));
            }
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
                        .filter(|(key, _)| !declared || *key != "$ref" && !is_idle(map, key))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect()
                };
                let (before, after) = (fixpoint(&old, &self.old), fixpoint(&new, &self.new));
                walk.written = None;
                walk.enter_pair(&before, &after);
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
        let lists = if role == Role::Schema && !walk.unread {
            paired_lists(before, after, (&self.old, &self.new))
        } else {
            Vec::new()
        };
        // Shared keys are walked in key order, whatever order either side
        // writes them in: the expansion budget is spent in walk order, and
        // the reference model walks the same way. A `const` comes first: the
        // value-set rule reads it together with `enum`. The results keep each
        // side's own key order.
        let mut keys: Vec<&String> = before
            .keys()
            .filter(|key| after.contains_key(*key))
            .collect();
        keys.sort_unstable_by_key(|key| (role != Role::Schema || *key != "const", *key));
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
            let pair = if let Some((_, members)) = lists.iter().find(|(list, _)| list == key) {
                self.local_aligned(members, walk)
            } else if role == Role::Schema
                && let Some(members) = aligned_members(key, old_child, new_child)
            {
                self.local_aligned(&members, walk)
            } else {
                self.local(old_child, new_child, role.child(key), walk)
            };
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

/// The bounds that the first of two references on the way writes, and of the ends it has
/// none of those of the second.
fn first_written(
    first: Option<[Map<String, Value>; 2]>,
    second: Option<[Map<String, Value>; 2]>,
) -> Option<[Map<String, Value>; 2]> {
    let (mut first, second) = match (first, second) {
        (Some(first), Some(second)) => (first, second),
        (first, second) => return first.or(second),
    };
    for end in End::all() {
        if first.iter().any(|side| end.is_in(side)) {
            continue;
        }
        for (side, below) in first.iter_mut().zip(&second) {
            let keywords = end.keywords().iter();
            side.extend(
                keywords.filter_map(|key| Some((key.to_string(), below.get(*key)?.clone()))),
            );
        }
    }
    Some(first)
}

/// Reports the bounds that `written` has and the comparison of `old` with `new` says
/// nothing of ([`unreported`]).
fn keep_written(
    [before, after]: &[Map<String, Value>; 2],
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    walk: &mut LocalWalk,
) {
    if !walk.unread {
        let at = pointer_of(&walk.path);
        let found = unreported([before, after], old, new, &at);
        walk.members.extend(found);
    }
}
