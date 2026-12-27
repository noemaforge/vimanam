//! `DocResolver`: one document's components, serialized once each.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::diff::align::{Known, Targets};
use crate::models::{ApiDocumentation, Schema, Unevaluated, UnparsedSchema};
use crate::utils::KeywordForm;

#[cfg(test)]
use super::inspect::schema_json;
use super::inspect::{exceeds, weight};
use super::refname::{component_ref, excludes_null, is_idle, reference_name, sibling_keys};
#[cfg(test)]
use super::walk::Walk;
use super::{INLINE_LIMIT, MAX_RESOLVE_DEPTH};
use crate::diff::bounds::{BESIDE, End, InForce, Move, disagree, in_force, moves_of};

/// Resolves schemas against one document's components, converting each
/// component to a `Value` at most once. Single-threaded (interior mutability
/// via `RefCell`).
pub(crate) struct DocResolver<'a> {
    pub(crate) schemas: &'a IndexMap<String, Schema>,
    /// `definitions` entries that do not deserialise as a `Schema` (#188):
    /// components all the same, as written.
    pub(super) unparsed: Option<&'a IndexMap<String, UnparsedSchema>>,
    /// The local pointer targets the document references (#167), keyed by
    /// decoded pointer text (`/$defs/X`). A pointer target is a component for
    /// the walk's edge decision, but not an entity of the neutral surface.
    pub(super) pointer_targets: Option<&'a IndexMap<String, Schema>>,
    /// Component name -> serialized `Schema` (`None`: not a component).
    pub(super) components: RefCell<HashMap<String, Option<Rc<Value>>>>,
    /// Component name -> its [`weight`].
    weights: RefCell<HashMap<String, usize>>,
    /// Component name -> [`TargetBounds`], for a reference with bounds beside it.
    bounds: RefCell<HashMap<String, Rc<TargetBounds>>>,
    /// What the components accept, as far as pairing union members asks.
    known: Known,
    unevaluated: Unevaluated,
    /// [`crate::models::SourceText::siblings_apply`].
    pub(super) siblings_apply: bool,
}

impl Targets for DocResolver<'_> {
    fn declared(&self, name: &str) -> Option<Rc<Value>> {
        self.component_rc(name)
    }

    fn known(&self) -> &Known {
        &self.known
    }

    fn unevaluated(&self) -> Unevaluated {
        self.unevaluated
    }
}

impl<'a> DocResolver<'a> {
    pub(crate) fn new(schemas: &'a IndexMap<String, Schema>) -> Self {
        DocResolver {
            schemas,
            unparsed: None,
            pointer_targets: None,
            components: RefCell::new(HashMap::new()),
            weights: RefCell::new(HashMap::new()),
            bounds: RefCell::new(HashMap::new()),
            known: Known::default(),
            unevaluated: Unevaluated::UNKNOWN,
            siblings_apply: false,
        }
    }

    /// The resolver of a whole document: its schemas, plus the `definitions`
    /// entries that do not deserialise as one, kept as written (#188).
    pub(crate) fn for_doc(doc: &'a ApiDocumentation) -> Self {
        DocResolver {
            unparsed: Some(&doc.unparsed_schemas),
            pointer_targets: Some(&doc.pointer_targets),
            unevaluated: doc.source.unevaluated(),
            siblings_apply: doc.source.siblings_apply(),
            ..DocResolver::new(&doc.schemas)
        }
    }

    /// Component `name` as JSON: the serialized `Schema`, or the entry as
    /// written when it does not deserialise as one.
    pub(super) fn serialize(&self, name: &str) -> Option<Value> {
        match self.schemas.get(name) {
            Some(schema) => Some(serde_json::to_value(schema).unwrap_or(Value::Null)),
            None => match self
                .unparsed
                .and_then(|unparsed| unparsed.get(name))
                .map(|entry| entry.value.clone())
            {
                Some(value) => Some(value),
                // A pointer target (#167) is a component for resolution. It is
                // looked up after the declared components, so only a component
                // name that itself contains a `/` shadows a pointer key.
                None => self
                    .pointer_targets
                    .and_then(|targets| targets.get(name))
                    .map(|schema| serde_json::to_value(schema).unwrap_or(Value::Null)),
            },
        }
    }

    /// Pre-populates the component cache with an already-serialized value so
    /// changed components discovered in `PairResolver::with` are serialized once.
    pub(super) fn cache_component(&self, name: &str, value: Option<Rc<Value>>) {
        self.components.borrow_mut().insert(name.to_string(), value);
    }

    /// Every component name, in document order: the schemas, then the
    /// entries that do not deserialise as one.
    pub(crate) fn names(&self) -> impl Iterator<Item = &'a String> {
        let unparsed = self
            .unparsed
            .into_iter()
            .flat_map(|unparsed| unparsed.keys());
        let pointers = self
            .pointer_targets
            .into_iter()
            .flat_map(|targets| targets.keys());
        self.schemas.keys().chain(unparsed).chain(pointers)
    }

    /// The position of component `name` in [`Self::names`] (`usize::MAX`
    /// when it is not one).
    pub(crate) fn position(&self, name: &str) -> usize {
        if let Some(index) = self.schemas.get_index_of(name) {
            return index;
        }
        let unparsed = self.unparsed.map_or(0, IndexMap::len);
        if let Some(index) = self
            .unparsed
            .and_then(|unparsed| unparsed.get_index_of(name))
        {
            return self.schemas.len() + index;
        }
        self.pointer_targets
            .and_then(|targets| targets.get_index_of(name))
            .map_or(usize::MAX, |index| self.schemas.len() + unparsed + index)
    }

    /// The serialized component `name`, converted once per document.
    pub(crate) fn component_rc(&self, name: &str) -> Option<Rc<Value>> {
        if let Some(cached) = self.components.borrow().get(name) {
            return cached.clone();
        }
        let value = self.serialize(name).map(Rc::new);
        self.components
            .borrow_mut()
            .insert(name.to_string(), value.clone());
        value
    }

    /// The [`weight`] of component `name`, measured once.
    fn weight_of(&self, name: &str) -> usize {
        if let Some(&known) = self.weights.borrow().get(name) {
            return known;
        }
        let measured = self.component_rc(name).map_or(1, |value| weight(&value));
        self.weights.borrow_mut().insert(name.to_string(), measured);
        measured
    }

    fn target(&self, reference: &str) -> Option<Rc<Value>> {
        self.component_rc(&reference_name(reference)?)
    }

    /// Materialises `schema` as a self-contained JSON value with every
    /// component `$ref` replaced by its target, recursively.
    ///
    /// This is the resolved-shape view that `diff` compares: two operations
    /// whose objects are byte-identical still differ here when a shared schema
    /// they reference changed. Resolution rules:
    ///
    /// - An object of the form `{"$ref": r, ...siblings}` is replaced by the
    ///   target of `r`, with any sibling keys merged over it (siblings win).
    /// - A reference already being expanded on the current chain is left as
    ///   the literal `{"$ref": r}` object, so self-referential schemas
    ///   terminate.
    /// - A reference that cannot be resolved is likewise left literal, so two
    ///   specs that are equally unresolved compare equal instead of diverging.
    /// - Expansion stops after [`MAX_RESOLVE_DEPTH`] `$ref` hops on one chain;
    ///   anything beyond is kept as written. Descending plain objects and
    ///   arrays does not consume the budget.
    #[cfg(test)]
    pub(crate) fn resolve(&self, schema: &Schema) -> Value {
        self.resolve_value(&schema_json(schema))
    }

    /// [`Self::resolve`] over an already serialized schema.
    #[cfg(test)]
    pub(crate) fn resolve_value(&self, value: &Value) -> Value {
        let mut walk = Walk {
            stack: Vec::new(),
            max_levels: usize::MAX,
        };
        self.expand(value, 0, 0, &mut walk)
    }

    /// [`Self::resolve`], except that objects `levels` or more JSON levels
    /// below the root are left exactly as written (unresolved). Every object
    /// above that is identical to the full resolution, so a reader that only
    /// inspects keys of objects at depth `< levels` sees the same data.
    #[cfg(test)]
    pub(crate) fn resolve_shallow(&self, schema: &Schema, levels: usize) -> Value {
        let value = schema_json(schema);
        let mut walk = Walk {
            stack: Vec::new(),
            max_levels: levels,
        };
        self.expand(&value, 0, 0, &mut walk)
    }

    /// `depth` counts `$ref` expansions on the current chain; `level` counts
    /// JSON nesting (only consulted by shallow resolution).
    #[cfg(test)]
    fn expand(&self, value: &Value, depth: usize, level: usize, walk: &mut Walk) -> Value {
        match value {
            Value::Object(map) => {
                if level >= walk.max_levels {
                    return value.clone();
                }
                if let Some(Value::String(reference)) = map.get("$ref") {
                    return self.expand_ref(reference, map, depth, level, walk);
                }
                map.iter()
                    .map(|(key, child)| (key.clone(), self.expand(child, depth, level + 1, walk)))
                    .collect::<Map<String, Value>>()
                    .into()
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.expand(item, depth, level + 1, walk))
                .collect::<Vec<Value>>()
                .into(),
            other => other.clone(),
        }
    }

    #[cfg(test)]
    fn expand_ref(
        &self,
        reference: &str,
        map: &Map<String, Value>,
        depth: usize,
        level: usize,
        walk: &mut Walk,
    ) -> Value {
        if depth >= MAX_RESOLVE_DEPTH || walk.stack.iter().any(|on| on == reference) {
            // Cycle (or an implausibly long chain): keep the pointer as a
            // marker and stop here.
            return Value::Object(map.clone());
        }
        let Some(target) = self.target(reference) else {
            return Value::Object(map.clone());
        };

        walk.stack.push(reference.to_string());
        let resolved = match target.as_ref() {
            // A bare `{"$ref": r}` resolves to the target itself, whatever its
            // JSON type (a boolean target included).
            target if map.len() == 1 => self.expand(target, depth + 1, level, walk),
            target => {
                let merged = merge_sibling_keys(target, map.clone());
                self.expand(&merged, depth + 1, level, walk)
            }
        };
        walk.stack.pop();
        resolved
    }
}

impl DocResolver<'_> {
    /// The serialized component `name` (declared: edges only ever name
    /// declared components), or `Null`, shared without cloning.
    pub(crate) fn component_value_rc(&self, name: &str) -> Rc<Value> {
        self.component_rc(name)
            .unwrap_or_else(|| Rc::new(Value::Null))
    }

    /// The schema `map` without a `nullable: false` that says nothing there
    /// ([`Targets::is_idle`]).
    pub(super) fn as_read(&self, map: &Map<String, Value>) -> Map<String, Value> {
        let mut read = map.clone();
        if self.is_idle(map, "nullable") {
            read.shift_remove("nullable");
        }
        read
    }

    /// The value resolution gives `key` at the top of component `name`: its
    /// own key, else, while the component is a `$ref` to another declared
    /// component (whose siblings win, as in [`Self::resolve`]), that
    /// component's, hop by hop. `None` when no hop has it, or at a cycle,
    /// an undeclared target or [`MAX_RESOLVE_DEPTH`] hops, where resolution
    /// leaves the reference literal.
    pub(super) fn resolved_key(&self, name: &str, key: &str) -> Option<Value> {
        for (_, hop, is_last) in self.hops(name) {
            let map = hop.as_object()?;
            if let Some(value) = map.get(key)
                && (is_last || !is_idle(map, key))
            {
                return Some(value.clone());
            }
            if !is_last && key == "nullable" && excludes_null(map) {
                return None;
            }
        }
        None
    }

    /// The component `name` and, while it is a `$ref` to another declared one, that one:
    /// as far as [`Self::resolved_key`] goes, each with its name and whether it
    /// is no such reference.
    pub(super) fn hops(&self, name: &str) -> impl Iterator<Item = (String, Rc<Value>, bool)> {
        let mut seen = Vec::new();
        let mut next = Some(name.to_string());
        std::iter::from_fn(move || {
            let name = next.take()?;
            let hop = self.component_rc(&name)?;
            seen.push(name.clone());
            let target = hop
                .as_object()
                .and_then(component_ref)
                .filter(|name| self.declares(name));
            let is_last = target.is_none();
            next =
                target.filter(|target| !seen.contains(target) && seen.len() <= MAX_RESOLVE_DEPTH);
            Some((name, hop, is_last))
        })
    }

    /// The keywords `keys` of `map`, a reference to `name`: its siblings' where they are
    /// written, else the target's.
    pub(super) fn written_bounds<'k>(
        &self,
        name: &str,
        map: &Map<String, Value>,
        keys: impl Iterator<Item = &'k str>,
    ) -> Map<String, Value> {
        keys.filter_map(|key| {
            let own = map.get(key).cloned();
            Some((
                key.to_string(),
                own.or_else(|| self.resolved_key(name, key))?,
            ))
        })
        .collect()
    }

    /// What a reference to the component `name` says of bounds.
    pub(super) fn bounds_of(&self, name: &str) -> Rc<TargetBounds> {
        if let Some(known) = self.bounds.borrow().get(name) {
            return Rc::clone(known);
        }
        let hops: Vec<Rc<Value>> = self.hops(name).map(|(_, hop, _)| hop).collect();
        let hops: Vec<&Map<String, Value>> =
            hops.iter().filter_map(|hop| hop.as_object()).collect();
        let in_force = |end| {
            let mut found = InForce {
                keywords: Map::new(),
                is_all: true,
                apart: None,
            };
            for hop in hops.iter().rev() {
                let is_all = found.is_all;
                found = in_force(end, hop, &found.keywords);
                found.is_all &= is_all;
            }
            (end, found)
        };
        // A long `enum` counts as any value.
        let read = |key: &str| {
            let value = hops.iter().find_map(|hop| hop.get(key))?;
            (!exceeds(value, BESIDE_LIMIT)).then(|| (key.to_string(), value.clone()))
        };
        let found = Rc::new(TargetBounds {
            ends: End::all().map(in_force).collect(),
            is_chain: hops.len() > 1,
            beside: BESIDE.into_iter().filter_map(read).collect(),
        });
        let mut known = self.bounds.borrow_mut();
        known.insert(name.to_string(), Rc::clone(&found));
        found
    }

    /// Whether component `name` is a `definitions` entry that does not
    /// deserialise as a schema (#188).
    pub(crate) fn is_unparsed(&self, name: &str) -> bool {
        !self.schemas.contains_key(name)
            && self
                .unparsed
                .is_some_and(|unparsed| unparsed.contains_key(name))
    }

    /// Whether this document declares component `name`.
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.schemas.contains_key(name)
            || self
                .unparsed
                .is_some_and(|unparsed| unparsed.contains_key(name))
            || self
                .pointer_targets
                .is_some_and(|targets| targets.contains_key(name))
    }

    /// Whether `name` is a local pointer target rather than a declared
    /// component (#167). A pointer target is a component for the comparison
    /// walk, but it is not an entity of the neutral surface, so its changes are
    /// reported per reaching use.
    #[cfg_attr(not(feature = "openapi"), allow(dead_code))]
    pub(crate) fn is_pointer(&self, name: &str) -> bool {
        !self.schemas.contains_key(name)
            && !self
                .unparsed
                .is_some_and(|unparsed| unparsed.contains_key(name))
            && self
                .pointer_targets
                .is_some_and(|targets| targets.contains_key(name))
    }

    /// The schema `map`, a reference, with its target laid under it (siblings win,
    /// but for what [`is_idle`]), or `None` when it is unresolvable. For a reference
    /// that meets the inline schema `other`: a target that is no schema (#188) stands
    /// there without the siblings, or nothing would be left that differs (`laidUnder` in
    /// RefDiffRefs.lean). Two things the siblings do not win: a bound of the target that
    /// is stricter stays ([`in_force`]), and a `type` without `null` takes the target's
    /// `nullable` away ([`excludes_null`]). The ends of which it is not certain what is
    /// in force go to `open`.
    pub(super) fn merge_target(
        &self,
        map: &Map<String, Value>,
        other: &Map<String, Value>,
        is_old: bool,
        open: &mut OpenEnds,
    ) -> Option<Value> {
        let Some(Value::String(reference)) = map.get("$ref") else {
            return None;
        };
        let target = self.target(reference)?;
        if !matches!(*target, Value::Object(_) | Value::Bool(_)) {
            return Some(Value::clone(&target));
        }
        let beside = self.as_read(map);
        let mut merged = merge_owned(&target, beside);
        let (Some(below), Value::Object(merged_map)) = (target.as_object(), &mut merged) else {
            return Some(merged);
        };
        let nullable = |schema: &Map<String, Value>| schema.get("nullable") == Some(&true.into());
        // OpenAPI 3.0 does not say whether the siblings hold. So there `null` is what
        // differs from the other side.
        if excludes_null(map) && nullable(below) && (self.siblings_apply || nullable(other)) {
            merged_map.shift_remove("nullable");
        }
        for end in End::all() {
            if !end.is_in(map) {
                continue;
            }
            let mut found = in_force(end, map, below);
            let is_certain = found.is_all && self.siblings_apply;
            let moves = |side| {
                if is_old {
                    moves_of(end, side, other)
                } else {
                    moves_of(end, other, side)
                }
            };
            if !end.is_in(below) {
                // Another hop may write it.
                let is_last = component_ref(below).is_none_or(|name| !self.declares(&name));
                if !is_certain && is_last {
                    let (beside, below_moves) = (moves(map), moves(below));
                    if disagree(beside, below_moves) {
                        open.unclear.push(end);
                    } else if says_more(below_moves, beside) && beside.contains(&Move::Same) {
                        open.unclear.push(end);
                        open.silent.push(end);
                    }
                }
                continue;
            }
            if !is_certain {
                let (beside, below_moves) = (moves(&found.keywords), moves(below));
                if disagree(beside, below_moves) {
                    open.unclear.push(end);
                }
                if says_more(below_moves, beside) {
                    found = in_force(end, below, &Map::new());
                }
            }
            merged_map.retain(|key, _| !end.keywords().contains(&key.as_str()));
            merged_map.extend(found.keywords);
        }
        Some(merged)
    }
}

/// The ends of a bound of which it is not certain what is in force where a reference
/// meets an inline schema ([`DocResolver::merge_target`]).
#[derive(Default)]
pub(super) struct OpenEnds {
    pub(super) unclear: Vec<End>,
    /// Those that the siblings say nothing changed of, and the target alone does.
    pub(super) silent: Vec<End>,
}

/// What a component says of bounds, where each hop of it is a reference with siblings.
pub(super) struct TargetBounds {
    /// The keywords of each end that are in force at its top ([`in_force`]).
    ends: Vec<(End, InForce)>,
    /// Whether it is a reference itself.
    pub(super) is_chain: bool,
    /// Its [`BESIDE`] keywords.
    pub(super) beside: Map<String, Value>,
}

impl TargetBounds {
    pub(super) fn at(&self, end: End) -> &InForce {
        let of_end = self.ends.iter().find(|(known, _)| *known == end);
        &of_end.expect("every end").1
    }
}

/// The [`weight`] up to which a keyword of a target is looked at for a bound that every
/// use may write another of.
const BESIDE_LIMIT: usize = 256;

/// Whether what became of the target's own keywords ([`moves_of`]) says more than what
/// became of those in force beside the reference, where the latter do not say it all or
/// the siblings may be ignored: they may be what the other side writes too, and then
/// nothing would be reported.
fn says_more(below: [Move; 2], beside: [Move; 2]) -> bool {
    let ranks = |moves: [Move; 2]| {
        moves.map(|moved| match moved {
            Move::Same => 0,
            Move::Loosened => 1,
            Move::Tightened | Move::Both | Move::Unknown => 2,
        })
    };
    ranks(below).iter().max() > ranks(beside).iter().min()
}

/// A target being expanded (`Opened` in RefDiffInline.lean).
struct Opened {
    name: String,
    /// Its keywords that a sibling of the reference overrides.
    hidden: Vec<String>,
    /// Those of the siblings that it does not have.
    added: Added,
    /// The length of the path at which it was put in.
    depth: usize,
}

/// A set of keywords, with a fingerprint that stands for it wherever it has to
/// be written down: there can be as many references left in place as keywords.
#[derive(Default)]
struct Added {
    keys: HashSet<String>,
    fingerprint: u128,
}

impl Added {
    fn new(keys: Vec<String>) -> Self {
        let sum = |sum: u128, key: &String| sum.wrapping_add(Self::hash(key));
        Self {
            fingerprint: keys.iter().fold(0, sum),
            keys: keys.into_iter().collect(),
        }
    }

    /// The fingerprint of the set without the keywords in `map`: a sum over the
    /// keywords, so that only those have to be looked at.
    fn without(&self, map: &Map<String, Value>) -> u128 {
        map.keys()
            .filter(|key| self.keys.contains(*key))
            .fold(self.fingerprint, |sum, key| {
                sum.wrapping_sub(Self::hash(key))
            })
    }

    fn hash(key: &str) -> u128 {
        let digest = Sha256::digest(key.as_bytes());
        digest
            .iter()
            .take(16)
            .fold(0, |hash, byte| hash << 8 | u128::from(*byte))
    }
}

/// How a value is read where the walk does not follow references itself (`Reading`
/// in RefDiffInline.lean): what is beside a `$ref` means something else in a schema
/// than in data ([`is_idle`]). Data wherever a value is not known to be a schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reading {
    Schema,
    /// Named schemas (`$defs`).
    Named,
    /// A list of schemas (`allOf`).
    Listed,
    Data,
}

impl Reading {
    /// How the value of the schema keyword `key` is read (`""`: plain data).
    pub(crate) fn of(key: &str) -> Self {
        match KeywordForm::of(key) {
            KeywordForm::Schema => Reading::Schema,
            KeywordForm::SchemaMap => Reading::Named,
            KeywordForm::SchemaList => Reading::Listed,
            KeywordForm::Type | KeywordForm::Set | KeywordForm::Data => Reading::Data,
        }
    }

    pub(crate) fn entry(self, key: &str) -> Self {
        match self {
            Reading::Schema => Self::of(key),
            Reading::Named => Reading::Schema,
            Reading::Listed | Reading::Data => Reading::Data,
        }
    }

    pub(crate) fn item(self) -> Self {
        match self {
            Reading::Listed => Reading::Schema,
            _ => Reading::Data,
        }
    }

    /// How the target of a reference is read: as a schema only where one stands.
    pub(crate) fn target(self) -> Self {
        match self {
            Reading::Schema => Reading::Schema,
            _ => Reading::Data,
        }
    }
}

/// The state of one inlining.
struct Inlining {
    stack: Vec<Opened>,
    /// How much the targets may still add ([`weight`]).
    left: usize,
    /// For [`DocResolver::places`]: what stands for a target opened nowhere.
    places: Option<&'static str>,
    /// Whether this is to find changed `deprecated` keywords: then that one
    /// counts as overridden too, though it is an annotation.
    deprecations: bool,
}

impl Inlining {
    /// Whether the reference `map` to `name`, met while `open` is expanded, is
    /// left in place for it: everything overridden there is overridden here too.
    fn covers(open: &Opened, name: &str, map: &Map<String, Value>) -> bool {
        open.name == name && open.hidden.iter().all(|key| map.contains_key(key))
    }

    /// Says in a reference to `name` that is left in place what it stands for:
    /// the innermost place that covers it, and the keywords that only the
    /// siblings there added (`placeOf`).
    fn place(&self, name: &str, map: &mut Map<String, Value>) {
        let Some(nowhere) = self.places else {
            return;
        };
        let mut open = self.stack.iter().rev();
        let place = match open.find(|open| Self::covers(open, name, map)) {
            Some(open) => format!(" {} {:x}", open.depth, open.added.without(map)),
            None => format!(" {nowhere}"),
        };
        if let Some(Value::String(reference)) = map.get_mut("$ref") {
            if self.deprecations {
                reference.clear();
            }
            reference.push_str(&place);
        }
    }
}

/// The keywords that the siblings in `map` override in `target` and those that
/// they add to it, but for annotations (`deprecated` counts when looking for
/// `deprecations`). A target that is itself a reference passes its siblings on,
/// so there every one of them overrides (`hides` in RefDiffInline.lean).
fn overridden(
    target: &Value,
    map: &Map<String, Value>,
    deprecations: bool,
) -> (Vec<String>, Vec<String>) {
    let deprecated = map
        .keys()
        .filter(|key| deprecations && *key == "deprecated");
    sibling_keys(map)
        .chain(deprecated)
        .cloned()
        .partition(|key| {
            target
                .as_object()
                .is_some_and(|target| target.contains_key("$ref") || target.contains_key(key))
        })
}

/// Inlining, in place and with little on the stack per level: it recurses once
/// per level of the inlined value, which 64 targets of 100 levels each make
/// thousands.
impl DocResolver<'_> {
    /// `value` with every component reference replaced by its target (siblings
    /// merged over it), recursively. A reference is not replaced past
    /// [`MAX_RESOLVE_DEPTH`] targets being expanded, or when its target is one
    /// of them and everything overridden there is overridden here too: a keyword
    /// overridden above and not expanded here would be compared nowhere. What
    /// [`PairResolver::localize`] compares outside the schema grammar (#186).
    ///
    /// `left` is how much the targets may still add ([`weight`]); `None` when
    /// they add more. Each is counted whole, whatever a sibling hides of it.
    /// With `deprecations`, a `deprecated` counts as overridden like a keyword.
    pub(super) fn inline(
        &self,
        value: &Value,
        reading: Reading,
        left: &mut usize,
        deprecations: bool,
    ) -> Option<Value> {
        self.inline_with((value, reading), left, None, deprecations)
    }

    /// [`Self::inline`] with every reference that is left in place saying where
    /// its target was opened (`Side.places` in RefDiffInline.lean), or that it was
    /// opened nowhere, on the side `nowhere`. With `deprecations`, it says only
    /// that and no longer what it refers to ([`same_left_places`]).
    pub(super) fn places(
        &self,
        value: &Value,
        reading: Reading,
        nowhere: &'static str,
        deprecations: bool,
    ) -> Option<Value> {
        self.inline_with(
            (value, reading),
            &mut { INLINE_LIMIT },
            Some(nowhere),
            deprecations,
        )
    }

    fn inline_with(
        &self,
        (value, reading): (&Value, Reading),
        left: &mut usize,
        places: Option<&'static str>,
        deprecations: bool,
    ) -> Option<Value> {
        let mut value = value.clone();
        let mut inlining = Inlining {
            stack: Vec::new(),
            left: *left,
            places,
            deprecations,
        };
        self.inline_in_place(&mut value, reading, 0, &mut inlining)?;
        *left = inlining.left;
        Some(value)
    }

    fn inline_in_place(
        &self,
        value: &mut Value,
        reading: Reading,
        depth: usize,
        inlining: &mut Inlining,
    ) -> Option<()> {
        match value {
            Value::Object(map) if map.contains_key("$ref") => {
                *value = self.inline_reference(std::mem::take(map), reading, depth, inlining)?;
            }
            Value::Object(map) => {
                for (key, child) in map.iter_mut() {
                    self.inline_in_place(child, reading.entry(key), depth + 1, inlining)?;
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.inline_in_place(item, reading.item(), depth + 1, inlining)?;
                }
            }
            _ => {}
        }
        Some(())
    }

    /// What the component `name` says as its `deprecated`, itself or as an alias.
    fn deprecated(&self, name: &str) -> Option<Value> {
        let mut name = name.to_string();
        for _ in 0..MAX_RESOLVE_DEPTH {
            let target = self.declares(&name).then(|| self.component_rc(&name))??;
            let target = target.as_object()?;
            if let Some(said) = target.get("deprecated") {
                return Some(said.clone());
            }
            name = component_ref(target)?;
        }
        None
    }

    /// Replaces the reference `map` is by its target (`Side.opens`): not when
    /// too many are being expanded, nor when this one is and everything of it
    /// that was overridden there is overridden here too. Then it is an object
    /// like any other: what stands beside its `$ref` is compared nowhere else, so
    /// the references in there are still replaced.
    #[inline(never)]
    fn inline_reference(
        &self,
        mut map: Map<String, Value>,
        reading: Reading,
        depth: usize,
        inlining: &mut Inlining,
    ) -> Option<Value> {
        let name = component_ref(&map).filter(|name| self.declares(name));
        if name.is_some() && reading == Reading::Schema && is_idle(&map, "nullable") {
            map.shift_remove("nullable");
        }
        let stack = &inlining.stack;
        let target = name
            .as_ref()
            .filter(|name| {
                stack.len() < MAX_RESOLVE_DEPTH
                    && !stack.iter().any(|open| Inlining::covers(open, name, &map))
            })
            .and_then(|name| self.component_rc(name));
        let (name, target) = match (name, target) {
            (Some(name), Some(target)) => (name, target),
            (name, _) => {
                for (key, child) in map.iter_mut() {
                    self.inline_in_place(child, reading.entry(key), depth + 1, inlining)?;
                }
                if let Some(name) = name {
                    inlining.place(&name, &mut map);
                    if inlining.deprecations
                        && !map.contains_key("deprecated")
                        && let Some(said) = self.deprecated(&name)
                    {
                        map.insert("deprecated".into(), said);
                    }
                }
                return Some(Value::Object(map));
            }
        };
        inlining.left = inlining.left.checked_sub(self.weight_of(&name))?;
        let (hidden, added) = overridden(&target, &map, inlining.deprecations);
        inlining.stack.push(Opened {
            name,
            hidden,
            added: match inlining.places {
                Some(_) => Added::new(added),
                None => Added::default(),
            },
            depth,
        });
        // The siblings are moved from hop to hop: an alias chain does not copy
        // them again at each.
        let mut expanded = merge_owned(&target, map);
        self.inline_in_place(&mut expanded, reading.target(), depth, inlining)?;
        inlining.stack.pop();
        Some(expanded)
    }
}

/// Whether the references that both `old` and `new` leave in place at the same
/// position stand for the same places ([`DocResolver::places`] with
/// `deprecations`), whatever else differs between the two.
pub(super) fn same_left_places(old: &Value, new: &Value) -> bool {
    fn left(map: &Map<String, Value>) -> Option<&str> {
        let place = map.get("$ref")?.as_str()?;
        place.starts_with(' ').then_some(place)
    }
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            !matches!((left(old), left(new)), (Some(old), Some(new)) if old != new)
                && old
                    .iter()
                    .all(|(key, old)| new.get(key).is_none_or(|new| same_left_places(old, new)))
        }
        (Value::Array(old), Value::Array(new)) => old
            .iter()
            .zip(new)
            .all(|(old, new)| same_left_places(old, new)),
        _ => true,
    }
}

/// Lays the `$ref` object's sibling keys over its target (siblings win). A
/// `true` target leaves only the siblings (no `$ref`), and a `false` target
/// stays `false`: the conjunction with `false` accepts nothing (B-4). Any other
/// target that is no object (an unparsed `definitions` entry kept as written)
/// has no keywords to overlay.
fn merge_sibling_keys(target: &Value, mut map: Map<String, Value>) -> Value {
    if matches!(target, Value::Bool(false)) {
        return Value::Bool(false);
    }
    map.shift_remove("$ref");
    let Value::Object(target) = target else {
        return Value::Object(map);
    };
    let mut merged = target.clone();
    merged.extend(map);
    Value::Object(merged)
}

/// A reference object replaced by its target, one hop. A bare reference is its
/// target, whatever its JSON type (a `definitions` entry kept as written can be
/// `5`, #188), as RefDiff.lean's `merge t []` is.
fn merge_owned(target: &Value, map: Map<String, Value>) -> Value {
    if map.len() == 1 {
        return target.clone();
    }
    merge_sibling_keys(target, map)
}
