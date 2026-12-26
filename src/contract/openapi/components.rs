//! Shared-component and deprecation facts.

use super::facts::schema_kind;
use super::pointers::{is_schema_deprecation_pointer, value_change_presence, value_has_key};
use super::surface::{escape, native, operation_root};
use super::{method_lower, verdict};
use crate::Endpoint;
use crate::contract::*;
use crate::diff::{self, ValueChange, ValueChangeKind};
use crate::resolve::{DIFF_KEPT_LIMIT, PairResolver, RefEdge};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The neutral fact for one shared-component change (#181): subject the named
/// type (the old one for a removal, so it resolves in the old surface, else
/// the new one), the legacy directional verdict, and the reaching uses as
/// context. Its ID hashes the component, direction and schema change, never
/// the uses, so it does not depend on which operations reach the component.
///
/// A **pointer target** is not an entity (#167), so a change inside one is one
/// fact **per reaching use** instead: the subject is that use's argument or
/// result entity, `details.component` is the decoded pointer, and `native` has
/// no method or path — `native.pointer` is the pointer key followed by the
/// change's own pointer (`/$defs/Pet/properties/id`), a pointer into the input
/// document, the analogue of `/types/NAME` plus a pointer for a component.
/// `uses` is omitted because the fact has exactly one.
#[allow(clippy::too_many_arguments)]
pub(super) fn component_fact<'u>(
    component: &diff::ComponentRef,
    direction: diff::Direction,
    negated: bool,
    fail_closed: Option<diff::FailClosed>,
    change: &ValueChange,
    uses: &'u [diff::SchemaUse],
    severity: diff::Severity,
    pointer_target: bool,
    use_id_cache: &mut HashMap<&'u diff::SchemaUse, String>,
    use_ops: &mut HashMap<String, (String, String)>,
) -> Vec<Change> {
    let kind = if change.pointer == "/type" {
        ChangeKind::TypeKindChanged
    } else {
        schema_kind(change, false)
    };
    let name = if matches!(
        kind,
        ChangeKind::FieldRemoved | ChangeKind::EnumValueRemoved
    ) {
        &component.old
    } else {
        &component.new
    };
    let coordinate = format!("/types/{}", escape(name));
    let mut entries = serde_json::Map::new();
    for (key, value) in diff::json::component_entries(component, negated, fail_closed) {
        entries.insert(key.into(), value);
    }
    entries.insert("direction".into(), json!(direction.as_str()));
    entries.insert(
        "schema_change".into(),
        json!(diff::json::json_schema_change(change)),
    );
    for use_ in uses {
        use_id_cache
            .entry(use_)
            .or_insert_with(|| component_use_id(use_, use_ops));
    }
    let mut ids: Vec<String> = Vec::with_capacity(uses.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(uses.len());
    for use_ in uses {
        let id = use_id_cache[use_].as_str();
        if seen.insert(id) {
            ids.push(id.to_owned());
        }
    }
    let native_kind: String = fail_closed
        .map_or("component_schema_changed", diff::FailClosed::native_kind)
        .into();
    let details = Details::from(Value::Object(entries));
    // A pointer target is not an entity: one fact per reaching use, located by
    // its subject and by `details.component` because there is no coordinate.
    if pointer_target {
        return ids
            .iter()
            .map(|use_id| {
                let mut fact = Change {
                    id: String::new(),
                    subject: use_id.clone(),
                    kind,
                    severity: verdict(severity),
                    impacts: vec!["source".into()],
                    native: native(
                        None,
                        &format!("{}{}", component.new, change.pointer),
                        None,
                        None,
                        false,
                    ),
                    native_kind: native_kind.clone(),
                    details: details.clone(),
                    uses: Vec::new(),
                    same_edit_as: Vec::new(),
                    extensions: None,
                    accepted: false,
                    accept_reason: None,
                };
                fact.refresh_id();
                fact
            })
            .collect();
    }
    let mut fact = Change {
        id: String::new(),
        subject: entity_id(Format::Openapi, EntityKind::Type, &coordinate),
        kind,
        severity: verdict(severity),
        impacts: vec!["source".into()],
        native: native(
            None,
            &format!("{coordinate}{}", change.pointer),
            None,
            None,
            false,
        ),
        // A change that fails closed has its own rule (Breaking unless the
        // table classifies it).
        native_kind,
        details,
        uses: ids,
        same_edit_as: Vec::new(),
        extensions: None,
        accepted: false,
        accept_reason: None,
    };
    fact.refresh_id();
    vec![fact]
}

/// The use's argument or result ID, with its operation recorded for summary
/// counts when contract surfaces are omitted.
pub(super) fn component_use_id(
    use_: &diff::SchemaUse,
    use_ops: &mut super::facts::UseOperationMap,
) -> String {
    let root = operation_root(&use_.endpoint.path, &use_.endpoint.method);
    let id = match &use_.location {
        diff::UseLocation::Parameter { name, location } => entity_id(
            Format::Openapi,
            EntityKind::Argument,
            &format!("{root}/arguments/{}/{}", escape(location), escape(name)),
        ),
        diff::UseLocation::RequestBody { name, .. } => entity_id(
            Format::Openapi,
            EntityKind::Argument,
            &format!("{root}/arguments/body/{}", escape(name)),
        ),
        diff::UseLocation::Response { status, .. } => entity_id(
            Format::Openapi,
            EntityKind::Result,
            &format!("{root}/results/{}", escape(status)),
        ),
    };
    use_ops.entry(id.clone()).or_insert_with(|| {
        (
            use_.endpoint.path.clone(),
            method_lower(&use_.endpoint.method).into_owned(),
        )
    });
    id
}

/// Deprecation changes inside the component pairs the uses reach (#181
/// review). The independent type facts compare each type's declared schema,
/// so they miss a deprecation that only the pair comparison sees: across a
/// reference retargeted from `A` to a differently named `B`, or inside a
/// reference that met an inline schema and was expanded in place. Each
/// reached pair is compared once for `deprecated` keywords and reported at
/// the new type (`old_component` in details when the names differ), with the
/// reaching uses as context, unless the type's own fact already says it.
pub(super) fn component_deprecation_facts(
    changes: &mut Vec<Change>,
    resolver: &PairResolver,
    use_edges: Vec<(RefEdge, String)>,
) {
    let relevant =
        |edge: &RefEdge| edge.names.0 != edge.names.1 || !resolver.is_stable(&edge.names.0);
    let mut pairs: indexmap::IndexSet<(String, String)> = indexmap::IndexSet::new();
    let mut direct: Vec<Vec<String>> = Vec::new();
    let mut sources: Vec<Vec<usize>> = Vec::new();
    let intern = |names: (String, String),
                  pairs: &mut indexmap::IndexSet<(String, String)>,
                  direct: &mut Vec<Vec<String>>,
                  sources: &mut Vec<Vec<usize>>| {
        let (index, added) = pairs.insert_full(names);
        if added {
            direct.push(Vec::new());
            sources.push(Vec::new());
        }
        index
    };
    for (edge, subject) in use_edges.into_iter().filter(|(edge, _)| relevant(edge)) {
        let index = intern(edge.names, &mut pairs, &mut direct, &mut sources);
        if !direct[index].contains(&subject) {
            direct[index].push(subject);
        }
    }
    if pairs.is_empty() {
        return;
    }
    // The new type's own fact may already say the same (B gained the keyword
    // and A never had it there): report it once.
    let place = |subject: &str, value: &ValueChange| {
        let (before, after) = value_change_presence(&value.kind);
        let what = [&value.pointer, &before.to_string(), &after.to_string()].map(String::clone);
        (subject.to_string(), what)
    };
    let subject_of = |new: &str| {
        let coordinate = format!("/types/{}", escape(new));
        (
            entity_id(Format::Openapi, EntityKind::Type, &coordinate),
            coordinate,
        )
    };
    let mut own: HashSet<_> = changes
        .iter()
        .filter(|fact| fact.kind == ChangeKind::DeprecatedChanged)
        .filter(|fact| fact.details.get("old_component").is_none())
        .map(|fact| {
            let detail = |key: &str| {
                fact.details
                    .get(key)
                    .map_or(String::new(), Value::to_string)
            };
            let pointer = fact.details.get("pointer").and_then(Value::as_str);
            let pointer = pointer.unwrap_or_default().to_string();
            (
                fact.subject.clone(),
                [pointer, detail("before"), detail("after")],
            )
        })
        .collect();
    // Store only pairs that actually yield deprecation `ValueChange`s, dropping
    // localized schema trees immediately so peak RSS stays bounded.
    let mut dep_changes: indexmap::IndexMap<usize, Vec<ValueChange>> = indexmap::IndexMap::new();
    let mut direct_targets: Vec<String> = Vec::new();
    // The pairs something was inlined for.
    let mut inlined: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut again: Vec<usize> = Vec::new();
    let mut repeated = false;
    loop {
        while next < pairs.len() || !again.is_empty() {
            let index = again.pop().unwrap_or_else(|| {
                next += 1;
                next - 1
            });
            let (old, new) = pairs.get_index(index).expect("interned").clone();
            if old == new && !resolver.is_component_modified(&old) {
                let comp = resolver.old.component_value_rc(&old);
                direct_targets.clear();
                if resolver.direct_self_edges(&comp, &mut direct_targets) {
                    for target_name in direct_targets.drain(..) {
                        let target = intern(
                            (target_name.clone(), target_name),
                            &mut pairs,
                            &mut direct,
                            &mut sources,
                        );
                        if !sources[target].contains(&index) {
                            sources[target].push(index);
                        }
                    }
                    continue;
                }
                direct_targets.clear();
            }
            let old_val = resolver.old.component_value_rc(&old);
            let new_val = resolver.new.component_value_rc(&new);
            let (values, edges, weight) = localized_deprecations(resolver, &old_val, &new_val);
            for edge in edges.into_iter().filter(relevant) {
                let target = intern(edge.names, &mut pairs, &mut direct, &mut sources);
                if !sources[target].contains(&index) {
                    sources[target].push(index);
                }
            }
            if weight > 0 {
                inlined.push(index);
            }
            if values.is_empty() {
                dep_changes.shift_remove(&index);
            } else {
                dep_changes.insert(index, values);
            }
        }
        // Each fact that is not the type's own names all its uses, which are only
        // counted here: the lists of
        // all pairs together can be much larger than the report. As in `Components::finish`, a pair
        // whose facts multiply past the limit is compared once more, inlining
        // nothing, and so are all of them if that brings new uses.
        let mut copies = 0;
        inlined.retain(|index| dep_changes.contains_key(index));
        let over: Vec<usize> = inlined
            .iter()
            .copied()
            .filter(|index| {
                let uses = reaching(*index, &direct, &sources).len();
                let (subject, _) = subject_of(&pairs.get_index(*index).expect("interned").1);
                let facts = dep_changes[index]
                    .iter()
                    .filter(|value| !own.contains(&place(&subject, value)));
                let more = facts.count() * uses.saturating_sub(1);
                let fits = copies + more <= DIFF_KEPT_LIMIT;
                copies += if fits { more } else { 0 };
                !fits
            })
            .collect();
        if over.is_empty() {
            break;
        }
        resolver.cuts_inlined().exhaust();
        again = if repeated { inlined.clone() } else { over };
        repeated = true;
        inlined.retain(|index| !again.contains(index));
    }
    dep_changes.sort_unstable_keys();
    for (index, values) in dep_changes {
        let (old, new) = pairs.get_index(index).expect("interned");
        // Every use whose reference closure contains the pair, once a fact needs it.
        let mut uses: Option<Vec<String>> = None;
        let (subject, coordinate) = subject_of(new);
        for value in values {
            let place = place(&subject, &value);
            if own.contains(&place) {
                continue;
            }
            if old == new {
                own.insert(place);
            }
            let (before, after) = value_change_presence(&value.kind);
            let mut fact = Change {
                id: String::new(),
                subject: subject.clone(),
                kind: ChangeKind::DeprecatedChanged,
                severity: Severity::Review,
                impacts: vec!["source".into()],
                native: native(
                    None,
                    &format!("{coordinate}{}", value.pointer),
                    None,
                    None,
                    false,
                ),
                native_kind: "schema_deprecation".into(),
                details: {
                    let mut details = json!({"component": new});
                    if old != new {
                        details["old_component"] = json!(old);
                    }
                    details["pointer"] = json!(value.pointer);
                    details["before"] = before;
                    details["after"] = after;
                    mark_cut(&mut details, &value.pointer);
                    details.into()
                },
                uses: Vec::new(),
                same_edit_as: Vec::new(),
                extensions: None,
                accepted: false,
                accept_reason: None,
            };
            let uses = uses.get_or_insert_with(|| reaching(index, &direct, &sources));
            fact.uses = uses.clone();
            fact.refresh_id();
            changes.push(fact);
        }
    }
}

/// Every use whose reference closure contains the pair `index`, sorted: the
/// result does not depend on the order the closure is walked in.
fn reaching(index: usize, direct: &[Vec<String>], sources: &[Vec<usize>]) -> Vec<String> {
    #[cfg(test)]
    USE_LISTS.with(|count| count.set(count.get() + 1));
    let mut visited = vec![false; sources.len()];
    let mut stack = vec![index];
    visited[index] = true;
    let mut uses: std::collections::BTreeSet<&String> = std::collections::BTreeSet::new();
    while let Some(pair) = stack.pop() {
        uses.extend(&direct[pair]);
        for &source in &sources[pair] {
            if !visited[source] {
                visited[source] = true;
                stack.push(source);
            }
        }
    }
    uses.into_iter().cloned().collect()
}

/// The deprecation facts of one media type of a body or response compared
/// media type by media type (#154): its two schemas, localized like any use,
/// its edges collected for `component_deprecation_facts`, and `media_type` in
/// each fact's details.
#[allow(clippy::too_many_arguments)]
pub(super) fn use_deprecations(
    changes: &mut Vec<Change>,
    seen: &mut DeprecationsSeen,
    use_edges: &mut Vec<(RefEdge, String)>,
    deprecations: &mut DeprecationMemo,
    resolver: &PairResolver,
    endpoint: &Endpoint,
    subject: &str,
    left: &Value,
    right: &Value,
    (parameter_in, status): (Option<String>, Option<String>),
    media_type: Option<&str>,
) {
    let compared = deprecation_values(deprecations, resolver, left, right);
    let (values, edges, _) = &*compared;
    use_edges.extend(edges.iter().map(|edge| (edge.clone(), subject.to_string())));
    append_deprecation_facts(
        changes,
        seen,
        subject,
        endpoint,
        values,
        parameter_in,
        status,
        media_type,
    );
}

/// The `deprecated` changes between two values as they are.
fn deprecations(left: &Value, right: &Value) -> Vec<ValueChange> {
    let mut values = Vec::new();
    if value_has_key(left, "deprecated") || value_has_key(right, "deprecated") {
        // Only `deprecated` is read, so which references are declared is no matter.
        diff::diff_values(
            &semantic_attributes(left, &|_| false),
            &semantic_attributes(right, &|_| false),
            &mut String::new(),
            &mut values,
        );
        values.retain(|value| is_schema_deprecation_pointer(&value.pointer));
    }
    values
}

/// Whether a schema, or a map or list of them, can be at `pointer`.
fn holds_schemas(pointer: &str) -> bool {
    ["", "/name"]
        .iter()
        .any(|name| is_schema_deprecation_pointer(&format!("{pointer}{name}/deprecated")))
}

/// The `deprecated` changes between two schemas, the edges found on the way, and
/// what the changes weigh if something was inlined for them, else 0. A position
/// that was not compared, behind which something may have been deprecated, is a
/// change of what is written there: the diff itself does not report it when
/// nothing else changed behind it, since `deprecated` is an annotation.
fn localized_deprecations(
    resolver: &PairResolver,
    old: &Value,
    new: &Value,
) -> (Vec<ValueChange>, Vec<RefEdge>, usize) {
    let inlined = resolver.cuts_inlined();
    let (before, was_spent) = (inlined.total(), inlined.is_spent());
    let mut edges = Vec::new();
    let (left, right, cuts) =
        resolver.localize_for_deprecations(old, new, &mut edges, holds_schemas);
    let mut values = deprecations(&left, &right);
    values.extend(cuts);
    if inlined.total() == before {
        return (values, edges, 0);
    }
    let weight = diff::weight_of(&values);
    inlined.keep(weight);
    // As the comparison does with one that is more than a report may hold.
    if weight > DIFF_KEPT_LIMIT && !was_spent {
        drop((values, edges));
        return localized_deprecations(resolver, old, new);
    }
    (values, edges, weight)
}

/// Marks the fact for a position that was not compared: its `before` and
/// `after` are what is written there.
fn mark_cut(details: &mut Value, pointer: &str) {
    if !is_schema_deprecation_pointer(pointer) {
        details["fail_closed"] = json!("expansion_cut");
    }
}

/// The `deprecated` changes between two use schemas, localized, and the
/// edges localizing them recorded, per pair of schemas already compared, by
/// the pair's exact JSON text (#196): every use that compares the same pair
/// (a request and its response bodies, each media type, each endpoint
/// sharing a body) shares one walk.
pub(super) type DeprecationMemo =
    HashMap<(String, String), Rc<(Vec<ValueChange>, Vec<RefEdge>, usize)>>;

/// The `deprecated` changes between two use schemas once localized, and the
/// edges localizing them records (see [`DeprecationMemo`]). Every use that shares
/// one holds facts of its own, so past the limit it is compared again, which then
/// inlines nothing.
pub(super) fn deprecation_values(
    memo: &mut DeprecationMemo,
    resolver: &PairResolver,
    left: &Value,
    right: &Value,
) -> Rc<(Vec<ValueChange>, Vec<RefEdge>, usize)> {
    let key = (left.to_string(), right.to_string());
    let inlined = resolver.cuts_inlined();
    if let Some(compared) = memo.get(&key)
        && (compared.2 == 0 || !inlined.is_spent())
    {
        inlined.keep(compared.2);
        return Rc::clone(compared);
    }
    let compared = Rc::new(localized_deprecations(resolver, left, right));
    memo.insert(key, Rc::clone(&compared));
    compared
}

/// Where a deprecation fact is, as [`append_deprecation_facts`] dedups:
/// its pointer, then its native coordinate's method, path, parameter
/// location and status.
type DeprecationPlace = (String, String, String, Option<String>, Option<String>);

/// The deprecation facts in `changes` by [`DeprecationPlace`] (#196), so
/// that deduplicating a new fact compares it only with the facts at its
/// place: scanning every change per fact was quadratic, and a cut walk
/// reports hundreds of thousands. It indexes exactly the changes that scan
/// could match (deprecation facts with a string pointer and an OpenAPI
/// coordinate naming a method and path), and [`Self::push`] keeps it in
/// step with `changes`.
pub(super) struct DeprecationsSeen {
    by_place: HashMap<DeprecationPlace, Vec<usize>>,
}

#[cfg(test)]
thread_local! {
    /// Lists of uses built for deprecated components, so tests can pin that one
    /// is only built for a fact that needs it: together they can take more memory
    /// than everything else.
    pub(super) static USE_LISTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Existing facts [`append_deprecation_facts`] compared a new fact with,
    /// so tests can pin that it compares only those at the fact's place.
    pub(super) static DEPRECATION_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl DeprecationsSeen {
    /// The index of the changes reported so far.
    pub(super) fn new(changes: &[Change]) -> Self {
        let mut seen = DeprecationsSeen {
            by_place: HashMap::new(),
        };
        for (index, change) in changes.iter().enumerate() {
            seen.index(index, change);
        }
        seen
    }

    fn place(change: &Change) -> Option<DeprecationPlace> {
        if change.kind != ChangeKind::DeprecatedChanged {
            return None;
        }
        let pointer = change.details.get("pointer")?.as_str()?;
        match &change.native {
            NativeLocation::Openapi {
                method: Some(method),
                path: Some(path),
                parameter_in,
                status,
                ..
            } => Some((
                pointer.to_string(),
                method.clone(),
                path.clone(),
                parameter_in.clone(),
                status.clone(),
            )),
            _ => None,
        }
    }

    fn index(&mut self, index: usize, change: &Change) {
        if let Some(place) = Self::place(change) {
            self.by_place.entry(place).or_default().push(index);
        }
    }

    /// Appends `change` to `changes`, indexing it.
    fn push(&mut self, changes: &mut Vec<Change>, change: Change) {
        self.index(changes.len(), &change);
        changes.push(change);
    }
}

/// The `deprecated` changes `values` between two localized use schemas
/// (from [`deprecation_values`]) as facts on `subject`, skipping one
/// already reported at the same place. With a media type (#154) it is in
/// the details, and a fact is already reported when one on the same
/// subject at the same place names no media type or the same one.
#[allow(clippy::too_many_arguments)]
pub(super) fn append_deprecation_facts(
    changes: &mut Vec<Change>,
    seen: &mut DeprecationsSeen,
    subject: &str,
    endpoint: &Endpoint,
    values: &[ValueChange],
    parameter_in: Option<String>,
    status: Option<String>,
    media_type: Option<&str>,
) {
    for value in values {
        let (before, after) = match &value.kind {
            ValueChangeKind::Added(v) => {
                (json!({"present":false}), json!({"present":true,"value":v}))
            }
            ValueChangeKind::Removed(v) => {
                (json!({"present":true,"value":v}), json!({"present":false}))
            }
            ValueChangeKind::Changed { old, new } => (
                json!({"present":true,"value":old}),
                json!({"present":true,"value":new}),
            ),
        };
        let native = native(
            Some(endpoint),
            &value.pointer,
            parameter_in.clone(),
            status.clone(),
            true,
        );
        let mut details = json!({"pointer":value.pointer,"before":before,"after":after});
        mark_cut(&mut details, &value.pointer);
        if let Some(media_type) = media_type {
            details["media_type"] = json!(media_type);
        }
        let mut change = Change {
            id: String::new(),
            subject: subject.into(),
            kind: ChangeKind::DeprecatedChanged,
            severity: Severity::Review,
            impacts: vec!["source".into()],
            native,
            native_kind: "schema_deprecation".into(),
            details: details.into(),
            uses: Vec::new(),
            same_edit_as: Vec::new(),
            extensions: None,
            accepted: false,
            accept_reason: None,
        };
        change.refresh_id();
        // Every fact at this place has this kind, pointer, method, path,
        // parameter location and status; the media type decides the rest.
        let place = (
            value.pointer.clone(),
            endpoint.method.clone(),
            endpoint.path.clone(),
            parameter_in.clone(),
            status.clone(),
        );
        let at_place = seen.by_place.get(&place).map_or(&[][..], Vec::as_slice);
        let reported = at_place.iter().any(|&index| {
            #[cfg(test)]
            DEPRECATION_COMPARISONS.with(|count| count.set(count.get() + 1));
            let existing = &changes[index];
            // The place does not name the parameter; there is only one body.
            let same_parameter = existing.subject == change.subject
                || matches!(parameter_in.as_deref(), None | Some("body"));
            (media_type.is_none() && same_parameter)
                || (existing.subject == change.subject
                    && existing
                        .details
                        .get("media_type")
                        .is_none_or(|seen| seen == &json!(media_type)))
        });
        if !reported {
            seen.push(changes, change);
        }
    }
}
