//! What one member of a composition says, for the verdict of one that came or
//! went: whether it accepts `null`, whether it asserts anything, and which
//! properties and items it evaluates. A member may say all of that through a
//! reference, so it is found out here, where the documents are known, and kept in
//! the member's key ([`super::Member`]).
//!
//! Every answer is bounded by [`HOPS`]. What is not known is answered so that no
//! change is hidden. `formal/VimanamProofs/RefDiffAlign.lean` is the reference
//! model.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use serde_json::{Map, Value};

use super::{HOPS, Member, NULL, Targets, aligned, is_aligned_keyword, members, types_of_keyword};
use crate::diff::value::{
    Assertion, assertion, holds_ref, is_annotation, is_assertion_free, is_null_type, writes_null,
};
use crate::models::Unevaluated;
use crate::resolve::{is_idle, reference_name};

/// The component `map` refers to, whatever is beside the reference.
pub(super) fn target_name(map: &Map<String, Value>) -> Option<String> {
    reference_name(map.get("$ref")?.as_str()?)
}

/// The component `schema` refers to, when nothing that says anything is beside the
/// reference: annotations, and `nullable: false`.
pub(super) fn bare_reference(schema: &Map<String, Value>) -> Option<String> {
    schema
        .keys()
        .all(|key| key == "$ref" || is_annotation(key) || is_idle(schema, key))
        .then(|| target_name(schema))
        .flatten()
}

/// `ask` of the component `name`, with one hop less than `hops`. The answer is kept
/// in `known`. `false` where that is not declared or too far.
fn of_target(
    known: &RefCell<HashMap<(String, u8), bool>>,
    ask: fn(&Value, &dyn Targets, u8) -> bool,
    name: String,
    doc: &dyn Targets,
    hops: u8,
) -> bool {
    let Some(left) = hops.checked_sub(1) else {
        return false;
    };
    let key = (name, left);
    if let Some(known) = known.borrow().get(&key) {
        return *known;
    }
    let found = doc
        .declared(&key.0)
        .is_some_and(|target| ask(&target, doc, left));
    known.borrow_mut().insert(key, found);
    found
}

/// Whether `schema` is `{"type": "null"}`, itself or through references.
pub(super) fn denotes_null(schema: &Value, doc: &dyn Targets, hops: u8) -> bool {
    is_null_type(schema)
        || schema
            .as_object()
            .and_then(bare_reference)
            .is_some_and(|name| of_target(&doc.known().null_types, denotes_null, name, doc, hops))
}

/// Whether `schema` accepts everything, itself or through references.
pub(super) fn asserts_nothing(schema: &Value, doc: &dyn Targets, hops: u8) -> bool {
    if assertion(schema) == Assertion::Any {
        return true;
    }
    let target = || {
        let map = schema.as_object()?;
        let mut beside = map.keys().filter(|key| *key != "$ref");
        beside
            .all(|key| is_assertion_free(key) || is_idle(map, key))
            .then(|| target_name(map))?
    };
    target().is_some_and(|name| of_target(&doc.known().free, asserts_nothing, name, doc, hops))
}

// ── null ────────────────────────────────────────────────────────────────────

/// Whether all of the answers hold, `None` being an unknown one.
fn all(answers: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut known = Some(true);
    for answer in answers {
        match answer {
            Some(false) => return Some(false),
            Some(true) => {}
            None => known = None,
        }
    }
    known
}

/// Whether one of the answers holds. A union without members is no valid schema.
fn any(answers: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let mut known = None;
    let mut unknown = false;
    for answer in answers {
        match answer {
            Some(true) => return Some(true),
            Some(false) => known = Some(false),
            None => unknown = true,
        }
    }
    known.filter(|_| !unknown)
}

/// Whether exactly one holds. Where several do, `oneOf` refuses the value, but two
/// members that are both nullable are written to accept `null`: unknown.
fn one(answers: impl Iterator<Item = Option<bool>>) -> Option<bool> {
    let (mut found, mut empty) = (0, true);
    for answer in answers {
        empty = false;
        found += usize::from(answer?);
    }
    match found {
        _ if empty => None,
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Whether a `const` or a member of an `enum` is `null`. One that holds a reference
/// may stand for any value.
fn is_null_value(value: &Value) -> Option<bool> {
    if value.is_null() {
        Some(true)
    } else if holds_ref(value) {
        None
    } else {
        Some(false)
    }
}

/// Whether `schema` accepts `null`, `None` when that is not known.
pub(super) fn accepts_null(schema: &Value, doc: &dyn Targets, hops: u8) -> Option<bool> {
    match schema {
        Value::Bool(everything) => Some(*everything),
        Value::Object(map) => object_accepts_null(map, doc, hops),
        _ => None,
    }
}

/// [`accepts_null`] of a schema object. `nullable: true` accepts `null` whatever
/// else is written (Vimanam's reading of the keyword). What is beside a reference is
/// ignored in OpenAPI 3.0 and holds as well in 3.1, so where that decides, the
/// answer is not known.
pub(super) fn object_accepts_null(
    map: &Map<String, Value>,
    doc: &dyn Targets,
    hops: u8,
) -> Option<bool> {
    if map.get("nullable") == Some(&Value::Bool(true)) {
        return Some(true);
    }
    let own = || keywords_accept_null(map, doc, hops);
    if !map.contains_key("$ref") {
        return own();
    }
    let target = || {
        let key = (target_name(map)?, hops.checked_sub(1)?);
        if let Some(known) = doc.known().nulls.borrow().get(&key) {
            return *known;
        }
        let found = accepts_null(&*doc.declared(&key.0)?, doc, key.1);
        doc.known().nulls.borrow_mut().insert(key, found);
        found
    };
    match target() {
        Some(false) => Some(false),
        target if own() == Some(true) => target,
        _ => None,
    }
}

fn keywords_accept_null(map: &Map<String, Value>, doc: &dyn Targets, hops: u8) -> Option<bool> {
    all(map.iter().map(|(key, value)| match key.as_str() {
        "type" => types_of_keyword(value).map(|types| types & NULL != 0),
        "const" => is_null_value(value),
        "enum" => match value.as_array()?.as_slice() {
            [] => Some(false),
            values => any(values.iter().map(is_null_value)),
        },
        "allOf" | "anyOf" | "oneOf" => {
            let left = hops.checked_sub(1)?;
            if !value.is_array() && aligned(key, value).is_none() {
                return None;
            }
            let members = members(key, value).into_iter();
            let answers = members.map(|(_, member)| accepts_null(member, doc, left));
            match key.as_str() {
                "allOf" => all(answers),
                "anyOf" => any(answers),
                _ => one(answers),
            }
        }
        "not" => accepts_null(value, doc, hops.checked_sub(1)?).map(|accepts| !accepts),
        "if" | "$dynamicRef" | "$recursiveRef" => None,
        // Every other keyword is about one other type, or an annotation.
        _ => Some(true),
    }))
}

// ── properties and items ────────────────────────────────────────────────────

/// What an `allOf` member says about properties.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Declares {
    /// None that is known of.
    Nothing,
    /// Only optional ones, and nothing else.
    OnlyOptional,
    /// Some, beside other constraints, or too deep to tell.
    Some,
}

/// What an `allOf` member evaluates (JSON Schema 2020-12 §11): what an
/// `unevaluatedProperties` or `unevaluatedItems` that sees the member leaves alone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Says {
    pub(super) properties: Declares,
    pub(super) items: bool,
}

impl Says {
    /// What a member that cannot be read may say.
    const UNKNOWN: Self = Says {
        properties: Declares::Some,
        items: true,
    };

    /// Whether one of the `written` keywords may read what the member evaluates.
    /// Which schema holds the keyword is not looked for: it may be in any that
    /// refers to the one the member is in.
    pub(super) fn feeds(self, written: Unevaluated) -> bool {
        self.properties != Declares::Nothing && written.properties || self.items && written.items
    }
}

/// Keywords that evaluate no property and no item, beside those that assert
/// nothing. An unknown keyword may.
const EVALUATES_NOTHING: [&str; 32] = [
    "enum",
    "const",
    "not",
    "multipleOf",
    "maximum",
    "exclusiveMaximum",
    "minimum",
    "exclusiveMinimum",
    "maxLength",
    "minLength",
    "pattern",
    "maxItems",
    "minItems",
    "uniqueItems",
    "maxContains",
    "minContains",
    "maxProperties",
    "minProperties",
    "propertyNames",
    "dependentRequired",
    "contentEncoding",
    "contentMediaType",
    "contentSchema",
    "$defs",
    "definitions",
    "$id",
    "$anchor",
    "$dynamicAnchor",
    "$vocabulary",
    "discriminator",
    "xml",
    "externalDocs",
];

pub(super) fn says(schema: &Value, doc: &dyn Targets, hops: u8) -> Says {
    let Some(map) = schema.as_object() else {
        return Says {
            properties: Declares::Nothing,
            items: false,
        };
    };
    if map.contains_key("$ref") {
        let target = || {
            let key = (bare_reference(map)?, hops.checked_sub(1)?);
            if let Some(known) = doc.known().says.borrow().get(&key) {
                return Some(*known);
            }
            let found = says(&*doc.declared(&key.0)?, doc, key.1);
            doc.known().says.borrow_mut().insert(key, found);
            Some(found)
        };
        return target().unwrap_or(Says::UNKNOWN);
    }
    keywords_say(map, doc, hops).unwrap_or(Says::UNKNOWN)
}

/// [`says`] of a schema object without a reference, `None` when it holds a keyword
/// that is not known or is nested too deep.
fn keywords_say(map: &Map<String, Value>, doc: &dyn Targets, hops: u8) -> Option<Says> {
    let (mut some, mut only, mut items) = (false, true, false);
    let allows = |value: &Value| value != &Value::Bool(false);
    for (key, value) in map {
        let mut within = |nested: &mut dyn Iterator<Item = &Value>| {
            let left = hops.checked_sub(1)?;
            only &= key == "allOf";
            for schema in nested {
                let said = says(schema, doc, left);
                some |= said.properties != Declares::Nothing;
                only &= said.properties == Declares::OnlyOptional;
                items |= said.items;
            }
            Some(())
        };
        match key.as_str() {
            "properties" | "patternProperties" => {
                some |= value.as_object().is_some_and(|named| !named.is_empty());
            }
            // Any property may be one of these. `false` only forbids some.
            "additionalProperties" | "unevaluatedProperties" => {
                (some, only) = (some || allows(value), false);
            }
            "prefixItems" | "items" | "additionalItems" | "unevaluatedItems" | "contains" => {
                (items, only) = (items || allows(value), false);
            }
            "type" => only &= value == "object",
            "nullable" => {}
            "required" => only &= value.as_array().is_some_and(Vec::is_empty),
            key if is_aligned_keyword(key) => within(&mut value.as_array().into_iter().flatten())?,
            "if" | "then" | "else" => within(&mut std::iter::once(value))?,
            "dependentSchemas" | "dependencies" => {
                within(&mut value.as_object().into_iter().flat_map(Map::values))?;
            }
            key if is_assertion_free(key) => only &= key != "format",
            key if EVALUATES_NOTHING.contains(&key) => only = false,
            _ => return None,
        }
    }
    let properties = match (some, only) {
        (false, _) => Declares::Nothing,
        (true, true) => Declares::OnlyOptional,
        (true, false) => Declares::Some,
    };
    Some(Says { properties, items })
}

// ── a member without a partner ──────────────────────────────────────────────

/// What is known of the members of the list `key` that have no partner: the
/// schemas that hold the two lists, and their documents.
pub(super) struct Unpaired<'v> {
    key: &'v str,
    docs: (&'v dyn Targets, &'v dyn Targets),
    whole: (&'v Map<String, Value>, &'v Map<String, Value>),
    /// Whether each of `whole` accepts `null`, once asked.
    accepts: [OnceCell<Option<bool>>; 2],
}

impl<'v> Unpaired<'v> {
    pub(super) fn new(
        key: &'v str,
        whole: (&'v Map<String, Value>, &'v Map<String, Value>),
        docs: (&'v dyn Targets, &'v dyn Targets),
    ) -> Self {
        Unpaired {
            key,
            docs,
            whole,
            accepts: Default::default(),
        }
    }

    fn old_accepts_null(&self) -> Option<bool> {
        *self.accepts[0].get_or_init(|| object_accepts_null(self.whole.0, self.docs.0, HOPS))
    }

    fn new_accepts_null(&self) -> Option<bool> {
        *self.accepts[1].get_or_init(|| object_accepts_null(self.whole.1, self.docs.1, HOPS))
    }

    /// What the key of `schema` says, which only the old side has, or only the
    /// new one.
    pub(super) fn facts(&self, member: Member, schema: &Value, old: bool) -> Member {
        let doc = if old { self.docs.0 } else { self.docs.1 };
        if self.key == "allOf" {
            let said = says(schema, doc, HOPS);
            let written = self.docs.0.unevaluated().or(self.docs.1.unevaluated());
            return Member {
                declares_properties: if old {
                    said.properties != Declares::Nothing
                } else {
                    said.properties == Declares::OnlyOptional
                },
                feeds_unevaluated: said.feeds(written),
                asserts_nothing: assertion(schema) != Assertion::Any
                    && asserts_nothing(schema, doc, HOPS),
                ..member
            };
        }
        if old {
            return Member {
                null_elsewhere: is_null_type(schema) && self.new_accepts_null() == Some(true),
                ..member
            };
        }
        let writes = writes_null(schema);
        // `null` that the rest of the schema refuses does not come in here.
        let accepts = !writes
            && accepts_null(schema, doc, HOPS) != Some(false)
            && self.new_accepts_null() != Some(false);
        Member {
            accepts_null: accepts,
            null_elsewhere: (accepts || writes) && self.old_accepts_null() == Some(true),
            ..member
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Known;
    use super::super::tests::{Doc, r};
    use super::*;
    use serde_json::json;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Keywords, references, values and compositions, and what is not known.
    #[test]
    fn whether_a_schema_accepts_null() {
        let chain = |length: usize, end: Value| -> Value {
            (0..length).fold(end, |of, _| json!({"anyOf": [of]}))
        };
        let doc = Doc::new(json!({
            "Null": {"type": "null"},
            "Nullable": {"type": "string", "nullable": true},
            "Text": {"type": "string"},
            "Any": {},
            "Chain": r("Null"),
            "Loop": r("Loop"),
        }));
        let (yes, no, unknown) = (Some(true), Some(false), None);
        for (schema, expected) in [
            (json!({}), yes),
            (json!(true), yes),
            (json!(false), no),
            (json!({"type": "null"}), yes),
            (json!({"type": "string"}), no),
            (json!({"type": ["string", "null"]}), yes),
            (json!({"type": "string | null"}), yes),
            (json!({"type": "text"}), unknown),
            (json!({"type": "string", "nullable": true}), yes),
            (json!({"type": "string", "nullable": false}), no),
            // About other types.
            (json!({"required": ["a"], "minLength": 1, "x": 1}), yes),
            (json!({"const": null}), yes),
            (json!({"const": "a"}), no),
            (json!({"const": {"$ref": "#/x"}}), unknown),
            (json!({"enum": ["a", null]}), yes),
            (json!({"enum": ["a"]}), no),
            (json!({"enum": []}), no),
            (json!({"enum": ["a", {"$ref": "#/x"}]}), unknown),
            (json!({"type": "string", "enum": ["a", null]}), no),
            (r("Null"), yes),
            (r("Nullable"), yes),
            (r("Any"), yes),
            (r("Chain"), yes),
            (r("Text"), no),
            (r("Gone"), unknown),
            (r("Loop"), unknown),
            // Beside a reference.
            (
                json!({"$ref": "#/components/schemas/Text", "nullable": true}),
                yes,
            ),
            (
                json!({"$ref": "#/components/schemas/Null", "nullable": false}),
                yes,
            ),
            (
                json!({"$ref": "#/components/schemas/Null", "type": "string"}),
                unknown,
            ),
            (
                json!({"$ref": "#/components/schemas/Text", "type": "null"}),
                no,
            ),
            // Compositions.
            (json!({"allOf": [{}, r("Null")]}), yes),
            (json!({"allOf": [r("Text"), r("Null")]}), no),
            (json!({"allOf": [r("Gone"), r("Null")]}), unknown),
            (json!({"allOf": [r("Gone"), r("Text")]}), no),
            (json!({"anyOf": [r("Text"), r("Null")]}), yes),
            (json!({"anyOf": [r("Gone"), r("Null")]}), yes),
            (json!({"anyOf": [r("Gone"), r("Text")]}), unknown),
            (json!({"anyOf": [r("Text"), {"type": "number"}]}), no),
            (json!({"anyOf": []}), unknown),
            (json!({"oneOf": [r("Text"), r("Null")]}), yes),
            (json!({"oneOf": [r("Text")]}), no),
            (json!({"oneOf": [r("Nullable"), r("Null")]}), unknown),
            (json!({"oneOf": [r("Gone"), r("Null")]}), unknown),
            (
                json!({"type": "object", "anyOf": [{"required": ["a"]}]}),
                no,
            ),
            (json!({"not": {"type": "null"}}), no),
            (json!({"not": r("Text")}), yes),
            (json!({"not": r("Gone")}), unknown),
            (json!({"if": {}, "then": {"type": "string"}}), unknown),
            (json!({"$dynamicRef": "#x"}), unknown),
            // As deep as is followed, and deeper.
            (chain(HOPS.into(), json!({"type": "null"})), yes),
            (
                chain(usize::from(HOPS) + 1, json!({"type": "null"})),
                unknown,
            ),
        ] {
            assert_eq!(accepts_null(&schema, &doc, HOPS), expected, "{schema}");
            // The answers are kept, and stay the same.
            assert_eq!(accepts_null(&schema, &doc, HOPS), expected, "{schema}");
        }
    }

    #[test]
    fn whether_a_schema_asserts_nothing() {
        let doc = Doc::new(json!({
            "Any": {"description": "d"}, "Chain": r("Any"), "Loop": r("Loop"), "Text": {"type": "string"},
        }));
        for (schema, expected) in [
            (json!(true), true),
            (json!({"title": "t"}), true),
            (r("Any"), true),
            (r("Chain"), true),
            (
                json!({"$ref": "#/components/schemas/Any", "description": "d"}),
                true,
            ),
            (
                json!({"$ref": "#/components/schemas/Any", "minLength": 1}),
                false,
            ),
            (
                json!({"$ref": "#/components/schemas/Any", "nullable": false}),
                true,
            ),
            (
                json!({"$ref": "#/components/schemas/Any", "nullable": true}),
                false,
            ),
            (r("Text"), false),
            (r("Loop"), false),
            (r("Gone"), false),
            (json!(false), false),
        ] {
            assert_eq!(asserts_nothing(&schema, &doc, HOPS), expected, "{schema}");
            // The answers are kept, and stay the same.
            assert_eq!(asserts_nothing(&schema, &doc, HOPS), expected, "{schema}");
        }
    }

    /// Counts how often a component is read.
    struct Counted(Doc, Cell<usize>);

    impl Targets for Counted {
        fn declared(&self, name: &str) -> Option<Rc<Value>> {
            self.1.set(self.1.get() + 1);
            self.0.declared(name)
        }
        fn known(&self) -> &Known {
            self.0.known()
        }
        fn unevaluated(&self) -> Unevaluated {
            self.0.unevaluated()
        }
    }

    /// Any number of members can refer to one component, which can be large.
    #[test]
    fn a_component_is_read_once_for_all_that_refer_to_it() {
        let doc = Doc::new(json!({"Chain": r("End"), "End": {"x-0": 0, "x-1": 1}}));
        let doc = Counted(doc, Cell::new(0));
        for (what, ask) in [
            (
                "asserts_nothing",
                (|schema, doc| {
                    asserts_nothing(schema, doc, HOPS);
                }) as fn(&Value, &dyn Targets),
            ),
            ("denotes_null", |schema, doc| {
                denotes_null(schema, doc, HOPS);
            }),
            ("accepts_null", |schema, doc| {
                accepts_null(schema, doc, HOPS);
            }),
            ("says", |schema, doc| {
                says(schema, doc, HOPS);
            }),
        ] {
            doc.1.set(0);
            for i in 0..100 {
                ask(
                    &json!({"$ref": "#/components/schemas/Chain", "title": i}),
                    &doc,
                );
            }
            assert_eq!(doc.1.get(), 2, "{what}");
        }
    }

    #[test]
    fn whether_a_member_evaluates_items() {
        let doc = Doc::new(json!({"List": {"type": "array", "items": {}}}));
        for (schema, expected) in [
            (json!({"type": "array"}), false),
            (json!({"minItems": 1, "uniqueItems": true}), false),
            (json!({"items": false}), false),
            (json!({"not": r("List")}), false),
            (json!({"items": {}}), true),
            (json!({"prefixItems": [{}]}), true),
            (json!({"contains": {}}), true),
            (json!({"unevaluatedItems": {}}), true),
            (r("List"), true),
            (json!({"if": {"contains": {}}}), true),
            (json!({"dependentSchemas": {"a": r("List")}}), true),
            (json!({"allOf": [r("List")]}), true),
            // Not known.
            (r("Gone"), true),
            (json!({"$dynamicRef": "#x"}), true),
        ] {
            assert_eq!(says(&schema, &doc, HOPS).items, expected, "{schema}");
        }
    }
}
