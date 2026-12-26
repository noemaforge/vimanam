//! Certifying that two values outside the schema grammar are the same once
//! inlined, without inlining them (`certified` in
//! formal/VimanamProofs/RefDiffInline.lean, proved never wrong by
//! `certified_sound`).
//!
//! Two sides that are equal as written, and whose targets are equal as far as
//! each is read, are equal inlined, however large that is. How a target is read
//! matters: as data (`default`, a `const`) everything in it counts, as a schema
//! (`if`, `$defs`) its annotations and the order of its sets do not.

use std::cell::RefCell;
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::diff::values_equal;
use crate::utils::{ANNOTATION_KEYS, KeywordForm, canonicalize_schema_value};

use super::doc::{DocResolver, Reading as Position};
use super::inspect::contains_ref;
use super::refname::{is_idle, reference_name};

/// How a reference's target is read where the reference stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Reading {
    Schema,
    Data,
    /// Only for `deprecated`: nothing says it.
    NotDeprecated,
    /// Only for `deprecated`: both sides say it in the same places. The inlining
    /// reads the value as the position says.
    Outline(Position),
}

impl Reading {
    /// How the inlining reads something in a value read like this.
    fn within(self, step: impl FnOnce(Position) -> Position) -> Self {
        match self {
            Reading::Outline(position) => Reading::Outline(step(position)),
            reading => reading,
        }
    }
}

/// One target as it is read somewhere (`TargetUse.target`).
type Use = (String, Reading);

/// The certificates of one diff: whether each use is the same in both
/// documents, worked out once, when a position first needs it.
#[derive(Default)]
pub(super) struct Certificates {
    known: RefCell<HashMap<Use, bool>>,
}

impl Certificates {
    /// Whether `old` and `new`, values of the keyword `key` (`""`: plain data)
    /// already canonicalised, are certain to be the same once inlined.
    pub(super) fn certify(
        &self,
        docs: (&DocResolver, &DocResolver),
        key: &str,
        old: &Value,
        new: &Value,
    ) -> bool {
        values_equal(old, new)
            && (self.reach_same(
                docs,
                uses_in(|uses| data_uses(old, uses) & data_uses(new, uses)),
            ) || self.reach_same(
                docs,
                uses_in(|uses| keyword_uses(key, old, uses) & keyword_uses(key, new, uses)),
            ))
    }

    /// Whether `old` and `new` are certain not to differ in a `deprecated`
    /// keyword once inlined: nothing they reach has one, or both have the same
    /// ones, and the same references, in the same places. Whatever else differs
    /// does not matter. They are values of the keyword `key`.
    pub(super) fn certify_deprecations(
        &self,
        docs: (&DocResolver, &DocResolver),
        key: &str,
        old: &Value,
        new: &Value,
    ) -> bool {
        let both = |reading| {
            let mut uses = Vec::new();
            all_uses(old, reading, &mut uses);
            all_uses(new, reading, &mut uses);
            Some(uses)
        };
        (!has_deprecated(old)
            && !has_deprecated(new)
            && self.reach_same(docs, both(Reading::NotDeprecated)))
            || (outline_at(key, old, true) == outline_at(key, new, true)
                && self.reach_same(docs, both(Reading::Outline(Position::of(key)))))
    }

    /// Whether everything `uses` reaches is the same in both documents
    /// (`reachesSame`); `None` is a use no certificate covers.
    fn reach_same(&self, docs: (&DocResolver, &DocResolver), uses: Option<Vec<Use>>) -> bool {
        let Some(uses) = uses else {
            return false;
        };
        uses.iter().for_each(|used| self.settle(docs, used));
        let known = self.known.borrow();
        uses.iter().all(|used| known[used])
    }

    /// Decides `used` and everything it reaches that is not decided yet: a use
    /// is the same unless it differs itself or reaches one that does.
    fn settle(&self, docs: (&DocResolver, &DocResolver), used: &Use) {
        let mut known = self.known.borrow_mut();
        let mut found: Vec<Use> = Vec::new();
        let mut users: HashMap<Use, Vec<usize>> = HashMap::new();
        let mut differing: Vec<Use> = Vec::new();
        let mut todo = vec![used.clone()];
        while let Some(used) = todo.pop() {
            if known.contains_key(&used) {
                continue;
            }
            // Until a difference turns up, on a cycle too.
            known.insert(used.clone(), true);
            match targets(docs, &used) {
                None => differing.push(used.clone()),
                Some(next) => {
                    for target in next {
                        if known.get(&target) == Some(&false) {
                            differing.push(used.clone());
                        }
                        users.entry(target.clone()).or_default().push(found.len());
                        todo.push(target);
                    }
                }
            }
            found.push(used);
        }
        while let Some(used) = differing.pop() {
            known.insert(used.clone(), false);
            for user in users.remove(&used).unwrap_or_default() {
                differing.push(found[user].clone());
            }
        }
    }
}

/// The uses in the target of `used`, or `None` when it is not the same in both
/// documents, or holds one no certificate covers (`Stable`). A target read as a
/// schema has to be an object: beside a reference to anything else even an
/// annotation decides what inlining gives.
fn targets(docs: (&DocResolver, &DocResolver), (name, reading): &Use) -> Option<Vec<Use>> {
    match (docs.0.declares(name), docs.1.declares(name)) {
        (false, false) => return Some(Vec::new()),
        (true, true) => {}
        // Missing, it says nothing.
        _ if *reading == Reading::NotDeprecated => {}
        _ => return None,
    }
    let old = docs.0.component_value_rc(name);
    let new = docs.1.component_value_rc(name);
    let every_use = || {
        let mut uses = Vec::new();
        all_uses(&old, *reading, &mut uses);
        all_uses(&new, *reading, &mut uses);
        Some(uses)
    };
    let (same, uses) = match reading {
        Reading::NotDeprecated => (!has_deprecated(&old) && !has_deprecated(&new), every_use()),
        Reading::Outline(position) => (
            old.is_object()
                && new.is_object()
                && outline(&old, *position, false, true) == outline(&new, *position, false, true),
            every_use(),
        ),
        Reading::Data => (
            values_equal(&old, &new),
            uses_in(|uses| data_uses(&old, uses) & data_uses(&new, uses)),
        ),
        Reading::Schema => {
            let canonical = |value: &Value| {
                let mut value = value.clone();
                canonicalize_schema_value(&mut value);
                value
            };
            (
                old.is_object()
                    && new.is_object()
                    && values_equal(&canonical(&old), &canonical(&new)),
                uses_in(|uses| schema_uses(&old, uses) & schema_uses(&new, uses)),
            )
        }
    };
    if same { uses } else { None }
}

/// The uses `collect` finds, unless it says that one is not covered.
fn uses_in(collect: impl FnOnce(&mut Vec<Use>) -> bool) -> Option<Vec<Use>> {
    let mut uses = Vec::new();
    collect(&mut uses).then_some(uses)
}

fn own_use(map: &Map<String, Value>, reading: Reading, uses: &mut Vec<Use>) {
    if let Some(Value::String(reference)) = map.get("$ref")
        && let Some(name) = reference_name(reference)
    {
        uses.push((name, reading));
    }
}

/// Every reference in `value`, wherever it is.
fn all_uses(value: &Value, reading: Reading, uses: &mut Vec<Use>) {
    match value {
        Value::Object(map) => {
            own_use(map, reading.within(Position::target), uses);
            map.iter().for_each(|(key, child)| {
                all_uses(child, reading.within(|position| position.entry(key)), uses);
            });
        }
        Value::Array(items) => items
            .iter()
            .for_each(|item| all_uses(item, reading.within(Position::item), uses)),
        _ => {}
    }
}

fn has_deprecated(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("deprecated") || map.values().any(has_deprecated),
        Value::Array(items) => items.iter().any(has_deprecated),
        _ => false,
    }
}

/// Whether `old` and `new`, inlined values of the keyword `key`, say
/// `deprecated` in the same places.
pub(super) fn says_the_same(key: &str, old: &Value, new: &Value) -> bool {
    outline_at(key, old, false) == outline_at(key, new, false)
}

/// The [`outline`] of a value of the keyword `key`.
fn outline_at(key: &str, value: &Value, refs: bool) -> Value {
    let named = KeywordForm::of(key) == KeywordForm::SchemaMap;
    outline(value, Position::of(key), named, refs)
}

/// What decides where `value` says `deprecated` once inlined: that keyword and,
/// with `refs`, the references with what stands beside them, and where they
/// are. `Null` when it holds neither. In a map of `named` schemas, `deprecated`
/// is a name. `position` is how the inlining reads `value`.
fn outline(value: &Value, position: Position, named: bool, refs: bool) -> Value {
    let mut out = Map::new();
    let mut add = |key: String, position: Position, child: &Value| {
        let named = !named && KeywordForm::of(&key) == KeywordForm::SchemaMap;
        let child = outline(child, position, named, refs);
        if !child.is_null() {
            out.insert(key, child);
        }
    };
    match value {
        Value::Object(map) => {
            map.iter()
                .for_each(|(key, child)| add(key.clone(), position.entry(key), child));
            // Whatever it is: a quoted `"true"` can change as well.
            if let Some(said) = map.get("deprecated")
                && !(named && said.is_object())
            {
                out.insert("deprecated".into(), Value::Array(vec![said.clone()]));
            }
            if let Some(Value::String(reference)) = map.get("$ref").filter(|_| refs) {
                let beside = map
                    .keys()
                    .filter(|key| !ANNOTATION_KEYS.contains(&key.as_str()))
                    .filter(|key| *key != "$ref" && !key.starts_with("x-"))
                    .filter(|key| position != Position::Schema || !is_idle(map, key));
                let mut beside: Vec<Value> = beside.map(|key| key.as_str().into()).collect();
                beside.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
                beside.insert(0, reference.as_str().into());
                out.insert("$ref".into(), Value::Array(beside));
            }
        }
        Value::Array(items) => items
            .iter()
            .enumerate()
            .for_each(|(index, item)| add(index.to_string(), position.item(), item)),
        _ => {}
    }
    if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    }
}

/// Whether all of `covered` are, each of them evaluated, since the uses are
/// collected on the way.
fn every(covered: impl Iterator<Item = bool>) -> bool {
    covered.fold(true, |all, one| all & one)
}

/// The uses in a value read as data (`dataUses`). This and the functions below
/// return whether a certificate covers all of them.
fn data_uses(value: &Value, uses: &mut Vec<Use>) -> bool {
    match value {
        Value::Object(map) => {
            own_use(map, Reading::Data, uses);
            every(map.values().map(|child| data_uses(child, uses)))
        }
        Value::Array(items) => every(items.iter().map(|item| data_uses(item, uses))),
        _ => true,
    }
}

/// The uses in a value read as a schema (`schemaUses`): none in its
/// annotations, which canonicalisation drops.
fn schema_uses(value: &Value, uses: &mut Vec<Use>) -> bool {
    match value {
        Value::Object(map) => {
            own_use(map, Reading::Schema, uses);
            every(map.iter().map(|(key, child)| {
                key.starts_with("x-")
                    || ANNOTATION_KEYS.contains(&key.as_str())
                    || keyword_uses(key, child, uses)
            }))
        }
        other => !contains_ref(other),
    }
}

/// The uses in the value of the schema keyword `key`, as canonicalisation reads
/// it (`keywordUses`). Not covered: a reference in a set or a `type`, whose
/// order inlining may change, or where a map or list of schemas is expected.
fn keyword_uses(key: &str, value: &Value, uses: &mut Vec<Use>) -> bool {
    match (KeywordForm::of(key), value) {
        (KeywordForm::SchemaMap, Value::Object(map)) => {
            !map.contains_key("$ref") & every(map.values().map(|child| schema_uses(child, uses)))
        }
        (KeywordForm::SchemaList, Value::Array(items)) => {
            every(items.iter().map(|item| schema_uses(item, uses)))
        }
        (KeywordForm::Schema, value) => schema_uses(value, uses),
        (KeywordForm::Data, value) => data_uses(value, uses),
        (_, value) => !contains_ref(value),
    }
}

#[cfg(all(test, feature = "openapi"))]
mod tests {
    use serde_json::json;

    use super::*;

    /// What a target says beside its references is read as the reference to it is:
    /// as a schema under `if`, as data under `default`.
    #[test]
    fn the_deprecations_of_a_target_are_read_as_its_reference_is() {
        let document = |beside: &str| {
            let text = format!(
                r##"{{"openapi": "3.1.0", "info": {{"title": "t", "version": "1"}}, "paths": {{}},
                "components": {{"schemas": {{
                    "X": {{"type": "string", "deprecated": true}},
                    "T": {{"not": {{"$ref": "#/components/schemas/X"{beside}}}}}
                }}}}}}"##
            );
            crate::parse_openapi_bytes(text.as_bytes(), "json", None).unwrap()
        };
        let [old, new] = [document(""), document(r#", "nullable": false"#)];
        let docs = (&DocResolver::for_doc(&old), &DocResolver::for_doc(&new));
        let target = json!({"$ref": "#/components/schemas/T"});
        for (key, same) in [("if", true), ("default", false)] {
            let known = Certificates::default();
            assert_eq!(
                known.certify_deprecations(docs, key, &target, &target),
                same,
                "{key}"
            );
        }
    }
}
