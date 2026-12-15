//! `DocResolver`: one document's components, serialized once each.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::{Map, Value};

use crate::models::{ApiDocumentation, Schema, UnparsedSchema};

use super::MAX_RESOLVE_DEPTH;
#[cfg(test)]
use super::inspect::schema_json;
use super::refname::{component_ref, reference_name};
#[cfg(test)]
use super::walk::Walk;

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
}

impl<'a> DocResolver<'a> {
    pub(crate) fn new(schemas: &'a IndexMap<String, Schema>) -> Self {
        DocResolver {
            schemas,
            unparsed: None,
            pointer_targets: None,
            components: RefCell::new(HashMap::new()),
        }
    }

    /// The resolver of a whole document: its schemas, plus the `definitions`
    /// entries that do not deserialise as one, kept as written (#188).
    pub(crate) fn for_doc(doc: &'a ApiDocumentation) -> Self {
        DocResolver {
            unparsed: Some(&doc.unparsed_schemas),
            pointer_targets: Some(&doc.pointer_targets),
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
                let merged = merge_sibling_keys(target, map);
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

    /// The value resolution gives `key` at the top of component `name`: its
    /// own key, else, while the component is a `$ref` to another declared
    /// component (whose siblings win, as in [`Self::resolve`]), that
    /// component's, hop by hop. `None` when no hop has it, or at a cycle,
    /// an undeclared target or [`MAX_RESOLVE_DEPTH`] hops, where resolution
    /// leaves the reference literal.
    pub(super) fn resolved_key(&self, name: &str, key: &str) -> Option<Value> {
        let mut seen = vec![name.to_string()];
        let mut current = self.component_rc(name)?;
        loop {
            if let Some(value) = current.get(key) {
                return Some(value.clone());
            }
            let next = component_ref(current.as_object()?)?;
            if !self.declares(&next) || seen.contains(&next) || seen.len() > MAX_RESOLVE_DEPTH {
                return None;
            }
            seen.push(next.clone());
            current = self.component_rc(&next)?;
        }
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
    pub(super) fn declares(&self, name: &str) -> bool {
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

    /// The `$ref` object `map` with its target laid under it, exactly as
    /// [`Self::resolve`] expands one hop (siblings win), or `None` when it is
    /// unresolvable, its component already on `stack`, or past
    /// [`MAX_RESOLVE_DEPTH`]. On `Some`, the component name is pushed onto
    /// `stack` for the caller to pop.
    pub(super) fn expand_once(
        &self,
        map: &Map<String, Value>,
        stack: &mut Vec<String>,
    ) -> Option<Value> {
        let name = component_ref(map)?;
        if stack.len() >= MAX_RESOLVE_DEPTH || stack.contains(&name) {
            return None;
        }
        let expanded = self.merge_target(map)?;
        stack.push(name);
        Some(expanded)
    }

    /// The `$ref` object `map` with its target laid under it, exactly as
    /// [`Self::resolve`] expands one hop (siblings win), or `None` when it is
    /// unresolvable.
    pub(super) fn merge_target(&self, map: &Map<String, Value>) -> Option<Value> {
        let Some(Value::String(reference)) = map.get("$ref") else {
            return None;
        };
        let target = self.target(reference)?;
        Some(match target.as_ref() {
            // A bare reference is its target, whatever its JSON type (a
            // `definitions` entry kept as written can be `5`, #188), as
            // RefDiff.lean's `merge t []` is.
            target if map.len() == 1 => target.clone(),
            target => merge_sibling_keys(target, map),
        })
    }
}

impl DocResolver<'_> {
    /// `value` with every component reference replaced by its target (siblings
    /// merged over it), recursively, as [`Self::resolve`] expands them; a
    /// component already on `stack` (by name), or past [`MAX_RESOLVE_DEPTH`]
    /// of them, stays the object as written. What [`PairResolver::localize`]
    /// compares outside the schema grammar (#186).
    pub(super) fn inline(&self, value: &Value, stack: &mut Vec<String>) -> Value {
        match value {
            Value::Object(map) => {
                if component_ref(map).is_some_and(|name| self.declares(&name)) {
                    match self.expand_once(map, stack) {
                        Some(expanded) => {
                            let out = self.inline(&expanded, stack);
                            stack.pop();
                            out
                        }
                        None => value.clone(),
                    }
                } else {
                    map.iter()
                        .map(|(key, child)| (key.clone(), self.inline(child, stack)))
                        .collect::<Map<String, Value>>()
                        .into()
                }
            }
            Value::Array(items) => items
                .iter()
                .map(|item| self.inline(item, stack))
                .collect::<Vec<Value>>()
                .into(),
            other => other.clone(),
        }
    }
}

/// Lays the `$ref` object's sibling keys over its target (siblings win). A
/// `true` target leaves only the siblings (no `$ref`), and a `false` target
/// stays `false`: the conjunction with `false` accepts nothing (B-4).
fn merge_sibling_keys(target: &Value, map: &Map<String, Value>) -> Value {
    match target {
        Value::Bool(false) => Value::Bool(false),
        Value::Object(target_map) => {
            let mut merged = target_map.clone();
            for (key, sibling) in map {
                if key != "$ref" {
                    merged.insert(key.clone(), sibling.clone());
                }
            }
            Value::Object(merged)
        }
        Value::Bool(true) => {
            let mut merged = Map::new();
            for (key, sibling) in map {
                if key != "$ref" {
                    merged.insert(key.clone(), sibling.clone());
                }
            }
            Value::Object(merged)
        }
        // A non-object, non-boolean target (an unparsed `definitions` entry
        // kept as written) has no keywords to overlay.
        _ => {
            let mut merged = Map::new();
            for (key, sibling) in map {
                if key != "$ref" {
                    merged.insert(key.clone(), sibling.clone());
                }
            }
            Value::Object(merged)
        }
    }
}
