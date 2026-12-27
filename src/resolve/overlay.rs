//! Whether the siblings of a `$ref` leave open what schema is in force (#284).
//!
//! A `type`, `format`, `enum`, `const` or `nullable` beside a `$ref` replaces the one of
//! its target in the comparison, though JSON Schema has both in force and OpenAPI 3.0
//! may ignore the one beside it. Where the two differ, a change that the replaced one
//! would show is not reported, and what a changed bound does to the values that are
//! accepted is not certain ([`crate::diff::Evidence::siblings_unclear`]; `replaces` in
//! RefDiffOverlay.lean).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use serde_json::{Map, Value};

use super::doc::DocResolver;
use super::inspect::sorted_text;
use super::refname::{excludes_null, is_idle};
use crate::diff::align::{NULL, types_of_keyword};

/// `type`, `format`, `enum` and `const`, and what the schema says of `null`.
const READ: usize = 5;
/// The place of the last one.
const NULLS: usize = 4;

/// What a schema says of `null`, as the number of a text would be.
const ACCEPTS: u32 = 0;
/// With `nullable: false`.
const REFUSES: u32 = 1;
/// With a `type` that is not `null`.
const EXCLUDES: u32 = 2;
/// The first number of a text.
const TEXTS: u32 = 3;

/// What one schema object writes, each as a number that stands for its text.
type Said = [Option<u32>; READ];

/// What a component says, where each hop of it is a reference with siblings.
struct Target {
    /// Per keyword what the hops write, from the outside in, without repeats.
    hops: [Vec<u32>; READ],
    /// Whether one of them replaces another.
    conflicts: bool,
}

/// What the components of two documents say of the keywords that this file is about.
/// Each text is read once, so that many uses of one long `enum` cost no more than one.
#[derive(Default)]
pub(super) struct Overlays {
    texts: RefCell<HashMap<String, u32>>,
    /// By component, of the old and the new document.
    own: [RefCell<HashMap<String, Said>>; 2],
    targets: [RefCell<HashMap<String, Rc<Target>>>; 2],
}

/// A reference: the document it is in (0 is the old one), its target and itself.
#[derive(Clone, Copy)]
pub(super) struct Reference<'r> {
    pub(super) side: usize,
    pub(super) doc: &'r DocResolver<'r>,
    pub(super) name: &'r str,
    pub(super) map: &'r Map<String, Value>,
}

/// Whether what a sibling says of the keyword at `index` replaces something else that
/// the target says. `nullable: true` beside a target whose `type` leaves `null` out is
/// how OpenAPI 3.0 writes a nullable reference, so there it replaces nothing; and a
/// `type` that leaves `null` out decides it from 3.1 on ([`excludes_null`]).
fn replaces(index: usize, above: u32, below: u32, siblings_apply: bool) -> bool {
    if index != NULLS {
        return above != below;
    }
    match (above, below) {
        (ACCEPTS, EXCLUDES) => siblings_apply,
        (ACCEPTS, REFUSES) => true,
        (_, ACCEPTS) => above != ACCEPTS && !siblings_apply,
        _ => false,
    }
}

impl Overlays {
    fn number(&self, text: String) -> Option<u32> {
        let mut texts = self.texts.borrow_mut();
        let next = TEXTS + u32::try_from(texts.len()).ok()?;
        Some(*texts.entry(text).or_insert(next))
    }

    fn said(&self, map: &Map<String, Value>, is_reference: bool) -> Said {
        let kind = |value: &Value| match types_of_keyword(value) {
            Some(NULL) => NULL.to_string(),
            Some(types) => (types & !NULL).to_string(),
            None => sorted_text(value),
        };
        let members = |value: &Value| match value {
            Value::Array(members) => {
                let mut texts: Vec<String> = members.iter().map(sorted_text).collect();
                texts.sort_unstable();
                texts.dedup();
                texts.join(",")
            }
            other => sorted_text(other),
        };
        let nullable = map.get("nullable").and_then(Value::as_bool);
        let nulls = match nullable {
            Some(true) => Some(ACCEPTS),
            Some(false) if !(is_reference && is_idle(map, "nullable")) => Some(REFUSES),
            _ => excludes_null(map).then_some(EXCLUDES),
        };
        let text = |key: &str, read: &dyn Fn(&Value) -> String| {
            map.get(key).and_then(|value| self.number(read(value)))
        };
        [
            text("type", &kind),
            text("format", &sorted_text),
            text("enum", &members),
            text("const", &sorted_text),
            nulls,
        ]
    }

    fn target(&self, reference: Reference) -> Rc<Target> {
        let Reference {
            side, doc, name, ..
        } = reference;
        if let Some(known) = self.targets[side].borrow().get(name) {
            return Rc::clone(known);
        }
        let mut found = Target {
            hops: Default::default(),
            conflicts: false,
        };
        for (name, hop, is_last) in doc.hops(name) {
            let Some(map) = hop.as_object() else {
                continue;
            };
            let known = self.own[side].borrow().get(&name).copied();
            let said = known.unwrap_or_else(|| {
                let said = self.said(map, !is_last);
                self.own[side].borrow_mut().insert(name, said);
                said
            });
            for (index, (hops, said)) in found.hops.iter_mut().zip(said).enumerate() {
                let Some(said) = said.filter(|said| hops.last() != Some(said)) else {
                    continue;
                };
                found.conflicts |= hops
                    .last()
                    .is_some_and(|&above| replaces(index, above, said, doc.siblings_apply));
                hops.push(said);
            }
        }
        let found = Rc::new(found);
        let mut known = self.targets[side].borrow_mut();
        known.insert(name.to_string(), Rc::clone(&found));
        found
    }

    /// What the siblings of `reference` say, what its target does, and whether a sibling
    /// replaces anything on the way.
    fn read(&self, reference: Reference) -> (Said, Rc<Target>, bool) {
        let said = self.said(reference.map, true);
        let target = self.target(reference);
        let conflicts = target.conflicts
            || (0..READ).any(|index| match (said[index], target.hops[index].first()) {
                (Some(above), Some(&below)) => {
                    replaces(index, above, below, reference.doc.siblings_apply)
                }
                _ => false,
            });
        (said, target, conflicts)
    }

    /// Whether what `reference` is compared as is not certain to be what is in force,
    /// where the other side is an inline schema.
    pub(super) fn is_unclear(&self, reference: Reference) -> bool {
        self.read(reference).2
    }

    /// The same for two references. Where both say the same throughout, the same is in
    /// force on both sides, whatever that is. Where the siblings may be ignored, a change
    /// of the target behind one is hidden as well.
    pub(super) fn are_unclear(&self, old: Reference, new: Reference) -> bool {
        let (old_said, old_target, old_conflicts) = self.read(old);
        let (new_said, new_target, new_conflicts) = self.read(new);
        let siblings_apply = old.doc.siblings_apply && new.doc.siblings_apply;
        let hides = |index: usize| {
            (old_said[index].is_some() || new_said[index].is_some())
                && old_target.hops[index] != new_target.hops[index]
        };
        if !siblings_apply && (0..READ).any(hides) {
            return true;
        }
        if !old_conflicts && !new_conflicts {
            return false;
        }
        fn all(said: Option<u32>, hops: &[u32]) -> impl Iterator<Item = u32> {
            let said = said.filter(|said| hops.first() != Some(said));
            said.into_iter().chain(hops.iter().copied())
        }
        (0..READ).any(|index| {
            !all(old_said[index], &old_target.hops[index])
                .eq(all(new_said[index], &new_target.hops[index]))
        })
    }
}
