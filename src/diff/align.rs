//! Which members of two `allOf`/`anyOf`/`oneOf` lists are compared with each
//! other (#281, #283).
//!
//! A list keyword of a schema has no order: `anyOf: [A, B]` and `anyOf: [B, A]`
//! are one schema, and a member that went away says nothing about the one after
//! it. [`align_lists`] pairs the members of two such lists, and
//! [`align_collapsed`] pairs a schema with one member of a union: `X` that became
//! `anyOf: [X, {"type": "null"}]`, or the reverse. Neither compares anything.
//! They rewrite both sides so that the comparison walk, the reference walk and
//! canonicalisation all see the pairing: an **aligned list** is an object whose
//! keys are [`Member`]s, the same key on both sides for a pair and on one side
//! for a member without a partner. No aligned list is ever reported.
//!
//! `formal/VimanamProofs/RefDiffAlign.lean` is the reference model of this
//! file; the refdiff harness holds the two together.

#[cfg(any(test, feature = "openapi"))]
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use serde_json::{Map, Value};

use super::value::{is_annotation, is_assertion_free, is_never_object, is_null_type};
use crate::models::{TYPE_UNION_SEPARATOR, Unevaluated};
use crate::resolve::{Reading, is_idle, reference_name};

mod says;
use says::{Says, Unpaired, bare_reference, denotes_null, target_name};

/// The union keywords, in the order they are looked for.
pub(crate) const UNIONS: [&str; 2] = ["anyOf", "oneOf"];

/// Whether the value of the keyword `key` is a list whose members are paired.
/// `prefixItems` is a list of schemas too, but its positions mean something.
pub(crate) fn is_aligned_keyword(key: &str) -> bool {
    key == "allOf" || UNIONS.contains(&key)
}

// ── aligned lists ───────────────────────────────────────────────────────────

/// Where one member of an aligned list is, which decides the pointer its
/// changes are reported at. In the order members are compared in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    /// The member of a union that the other side's whole schema became or was,
    /// when the **new** side is the one without the union: the schema itself is
    /// what a reader finds there, so changes are reported at its own pointer.
    Whole,
    /// Written by both sides: at its index in the new list.
    Both(usize),
    /// Written by the old side only: at its index in the old list.
    Old(usize),
    /// Written by the new side only: at its index in the new list.
    New(usize),
}

/// One key of an aligned list: where the member is, and what a verdict reads beside
/// its schema. All but `may_overlap` is about a member that one side writes
/// ([`says`]); [`super::Evidence`] has what each of them means for a reader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Member {
    pub(crate) place: Place,
    /// A member of a `oneOf` that may match a value another member matches, on
    /// either side ([`isolated`]): `oneOf` refuses such a value, so accepting
    /// more here can mean accepting less there.
    pub(crate) may_overlap: bool,
    /// A member of an `allOf` that declares properties: on the old side any, on
    /// the new side only optional ones, and nothing else.
    pub(crate) declares_properties: bool,
    /// A member of a union that the new side has and that accepts `null`, or may,
    /// without writing so itself ([`super::value::writes_null`]).
    pub(crate) accepts_null: bool,
    /// A member of a union that accepts `null`, which the other side accepts for
    /// certain.
    pub(crate) null_elsewhere: bool,
    /// A member of an `allOf` that evaluates what an `unevaluated*` keyword of
    /// either document may read.
    pub(crate) feeds_unevaluated: bool,
    /// A member of an `allOf` that accepts everything, through a reference.
    pub(crate) asserts_nothing: bool,
}

impl Member {
    /// A member of which nothing but its place is known.
    pub(crate) fn at(place: Place) -> Self {
        Member {
            place,
            may_overlap: false,
            declares_properties: false,
            accepts_null: false,
            null_elsewhere: false,
            feeds_unevaluated: false,
            asserts_nothing: false,
        }
    }

    /// Each finding with the letter that stands for it in the key.
    fn findings(&mut self) -> [(char, &mut bool); 6] {
        [
            ('o', &mut self.may_overlap),
            ('p', &mut self.declares_properties),
            ('n', &mut self.accepts_null),
            ('e', &mut self.null_elsewhere),
            ('u', &mut self.feeds_unevaluated),
            ('a', &mut self.asserts_nothing),
        ]
    }

    /// The key that stands for the member. No keyword or index starts with a
    /// NUL.
    pub(crate) fn key(mut self) -> String {
        let (class, index) = match self.place {
            Place::Whole => ('0', 0),
            Place::Both(index) => ('1', index),
            Place::Old(index) => ('2', index),
            Place::New(index) => ('3', index),
        };
        let found = self.findings().into_iter().filter(|(_, holds)| **holds);
        let found: String = found.map(|(letter, _)| letter).collect();
        format!("\0{class}{index:010}{found}")
    }

    /// The member `key` stands for.
    pub(crate) fn of(key: &str) -> Option<Member> {
        let rest = key.strip_prefix('\0')?;
        let (class, index) = (rest.as_bytes().first()?, rest.get(1..11)?);
        if !index.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let index = index.parse().ok()?;
        let place = match class {
            b'0' => Place::Whole,
            b'1' => Place::Both(index),
            b'2' => Place::Old(index),
            b'3' => Place::New(index),
            _ => return None,
        };
        let mut member = Member::at(place);
        let mut letters = rest[11..].chars().peekable();
        for (letter, holds) in member.findings() {
            *holds = letters.next_if_eq(&letter).is_some();
        }
        letters.next().is_none().then_some(member)
    }

    /// The index in the pointer of the member's changes, `None` for
    /// [`Place::Whole`].
    pub(crate) fn index(self) -> Option<usize> {
        match self.place {
            Place::Whole => None,
            Place::Both(index) | Place::Old(index) | Place::New(index) => Some(index),
        }
    }
}

/// `value`, the value of the keyword `key`, as an aligned list.
pub(crate) fn aligned<'v>(key: &str, value: &'v Value) -> Option<&'v Map<String, Value>> {
    let map = value.as_object()?;
    (is_aligned_keyword(key) && !map.is_empty() && map.keys().all(|key| Member::of(key).is_some()))
        .then_some(map)
}

/// The members of a list keyword's value, aligned or as written, each with what
/// its key says.
pub(crate) fn members<'v>(key: &str, value: &'v Value) -> Vec<(Option<Member>, &'v Value)> {
    match value {
        Value::Array(items) => items.iter().map(|item| (None, item)).collect(),
        _ => aligned(key, value)
            .into_iter()
            .flatten()
            .map(|(key, item)| (Member::of(key), item))
            .collect(),
    }
}

/// The two sides of an aligned list.
type Keyed<'v> = (&'v Map<String, Value>, &'v Map<String, Value>);

/// A side of an aligned list with no members is an empty object, which is what
/// an aligned list is not: the other side's keys say what it is.
fn aligned_pair<'v>(key: &str, old: &'v Value, new: &'v Value) -> Option<Keyed<'v>> {
    let (left, right) = (old.as_object()?, new.as_object()?);
    let fits =
        |value: &Value, map: &Map<String, Value>| map.is_empty() || aligned(key, value).is_some();
    (is_aligned_keyword(key)
        && !(left.is_empty() && right.is_empty())
        && fits(old, left)
        && fits(new, right))
    .then_some((left, right))
}

/// The members of two lists in the order they are compared in, each with its value
/// per side.
pub(crate) type Members<'v> = Vec<(Member, Option<&'v Value>, Option<&'v Value>)>;

/// The members of two sides of one aligned list, or `None` when this is not one.
pub(crate) fn aligned_members<'v>(
    key: &str,
    old: &'v Value,
    new: &'v Value,
) -> Option<Members<'v>> {
    let (left, right) = aligned_pair(key, old, new)?;
    let keys: BTreeSet<&String> = left.keys().chain(right.keys()).collect();
    Some(
        keys.into_iter()
            .filter_map(|key| Some((Member::of(key)?, left.get(key), right.get(key))))
            .collect(),
    )
}

// ── what a schema can accept ────────────────────────────────────────────────

/// The declared schemas of one document, and what is known of them.
pub(crate) trait Targets {
    /// The component a `$ref` names, if this document declares it.
    fn declared(&self, name: &str) -> Option<Rc<Value>>;
    /// What was already worked out.
    fn known(&self) -> &Known;
    /// Which `unevaluated*` keywords the document writes.
    fn unevaluated(&self) -> Unevaluated;
    /// Whether the keyword `key` of the schema `map` says nothing there: a
    /// `nullable: false` beside a reference this document declares
    /// ([`is_idle`]; `Side.idle` in RefDiffRefs.lean).
    fn is_idle(&self, map: &Map<String, Value>, key: &str) -> bool {
        is_idle(map, key) && target_name(map).is_some_and(|name| self.declared(&name).is_some())
    }
}

/// What is known of the components of one document, by name and by how many
/// more references are followed, on which the answer depends.
#[derive(Default)]
pub(crate) struct Known {
    shapes: RefCell<HashMap<(String, u8), Rc<Shape>>>,
    /// The values one component writes out, for the properties that refer to it.
    values: RefCell<HashMap<(String, u8), Option<Values>>>,
    says: RefCell<HashMap<(String, u8), Says>>,
    /// Whether one accepts `null`.
    nulls: RefCell<HashMap<(String, u8), Option<bool>>>,
    /// Whether one is `{"type": "null"}`, and whether it accepts everything. Both
    /// look at every key of it, and any number of members can refer to one.
    null_types: RefCell<HashMap<(String, u8), bool>>,
    free: RefCell<HashMap<(String, u8), bool>>,
    /// The title of one, by its hash.
    titles: RefCell<HashMap<String, Option<u64>>>,
}

/// A document whose references are not known.
#[cfg(any(test, feature = "openapi"))]
#[derive(Default)]
pub(crate) struct NoTargets(Known);

#[cfg(any(test, feature = "openapi"))]
impl Targets for NoTargets {
    fn declared(&self, _: &str) -> Option<Rc<Value>> {
        None
    }
    fn known(&self) -> &Known {
        &self.0
    }
    fn unevaluated(&self) -> Unevaluated {
        Unevaluated::UNKNOWN
    }
}

/// A set of instance types. `number` holds two of them, since every integer is
/// a number.
pub(crate) type Types = u8;

pub(crate) const INTEGER: Types = 1;
pub(crate) const FRACTION: Types = 1 << 1;
pub(crate) const STRING: Types = 1 << 2;
const BOOLEAN: Types = 1 << 3;
pub(crate) const OBJECT: Types = 1 << 4;
pub(crate) const ARRAY: Types = 1 << 5;
pub(crate) const NULL: Types = 1 << 6;
pub(crate) const ALL: Types = (1 << 7) - 1;

fn type_named(name: &str) -> Option<Types> {
    Some(match name {
        "integer" => INTEGER,
        "number" => INTEGER | FRACTION,
        "string" => STRING,
        "boolean" => BOOLEAN,
        "object" => OBJECT,
        "array" => ARRAY,
        "null" => NULL,
        _ => return None,
    })
}

/// The normalized representation used by the typed schema model.
pub(crate) fn types_of_name(union: &str) -> Option<Types> {
    union
        .split(TYPE_UNION_SEPARATOR)
        .try_fold(0, |types, name| Some(types | type_named(name)?))
}

/// The types the value of a `type` keyword names: the model's `"a | b"`, or a
/// JSON Schema array. `None` when a name is not one of the seven.
pub(crate) fn types_of_keyword(value: &Value) -> Option<Types> {
    match value {
        Value::String(union) => types_of_name(union),
        Value::Array(names) if !names.is_empty() => names
            .iter()
            .try_fold(0, |types, name| Some(types | type_named(name.as_str()?)?)),
        _ => None,
    }
}

/// How many values an enumeration may write to be looked at. Longer ones count
/// as any value of their types.
const VALUES_LIMIT: usize = 256;
/// The same for the values of one property.
const TAG_VALUES_LIMIT: usize = 64;
/// How many enumerated properties of one schema are looked at.
const TAGS_LIMIT: usize = 32;
/// How many values the members of one list may have together. Past it any two
/// members may overlap.
const LIST_LIMIT: usize = 1 << 18;
/// How many references and nested unions are followed to find what a schema
/// accepts. Past it a schema may accept anything.
const HOPS: u8 = 6;

/// A set of scalars, each by a hash of its text, in order and once. Two values
/// that share a hash count as one, which only makes two members look as if they
/// overlap.
type Values = Rc<[u64]>;

/// An upper bound of what a schema accepts.
#[derive(Debug, Clone)]
pub(crate) struct Shape {
    pub(crate) types: Types,
    /// Every value it accepts, when they are written out.
    values: Option<Values>,
    /// The properties whose values are written out.
    tags: Rc<BTreeMap<Rc<str>, Tag>>,
}

#[derive(Debug, Clone)]
struct Tag {
    values: Values,
    required: bool,
}

/// `sets` in one, or `None` when it holds more than `limit` values.
fn merged(sets: [&[u64]; 2], limit: usize) -> Option<Values> {
    let mut all = sets.concat();
    // Two runs in order, which a stable sort merges.
    all.sort();
    all.dedup();
    (all.len() <= limit).then(|| all.into())
}

impl Shape {
    fn any() -> Self {
        Shape {
            types: ALL,
            values: None,
            tags: Rc::default(),
        }
    }
}

/// The type of a scalar. `None` for an object or array.
fn scalar_type(value: &Value) -> Option<Types> {
    Some(match value {
        Value::Null => NULL,
        Value::Bool(_) => BOOLEAN,
        Value::String(_) => STRING,
        Value::Number(number) if number.as_f64()?.fract() == 0.0 => INTEGER,
        Value::Number(_) => FRACTION,
        Value::Array(_) | Value::Object(_) => return None,
    })
}

/// A scalar by the hash of its text, the same for two scalars that are one value
/// (JSON Schema: `1` is `1.0`). `None` for an object or array.
fn scalar(value: &Value) -> Option<u64> {
    let text = match value {
        // Large integers that share a text are told apart nowhere, which only
        // makes two members look as if they overlap. `-0.0` is `0`.
        Value::Number(number) => format!("{:?}", number.as_f64()? + 0.0),
        Value::Array(_) | Value::Object(_) => return None,
        _ => value.to_string(),
    };
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    Some(hasher.finish())
}

/// [`scalar`] of `null`.
fn null() -> u64 {
    scalar(&Value::Null).unwrap_or(0)
}

/// What the `enum` and `const` of a schema write out. `None` when neither is
/// written.
fn written(schema: &Map<String, Value>) -> Option<&[Value]> {
    match (schema.get("const"), schema.get("enum")) {
        (Some(constant), _) => Some(std::slice::from_ref(constant)),
        (None, Some(Value::Array(members))) => Some(members),
        _ => None,
    }
}

/// `written`, when all of it is scalars and there are at most `limit`. How many
/// there are is looked at first: a longer list is not read at all.
fn written_values(written: &[Value], limit: usize) -> Option<Values> {
    if written.len() > limit {
        return None;
    }
    let values = written.iter().map(scalar).collect::<Option<Vec<u64>>>()?;
    merged([&values, &[]], limit)
}

/// The types of the values `written`. An object may be a reference, which stands
/// for any value.
fn written_types(written: &[Value]) -> Types {
    let types = written.iter().map(|value| {
        let other = if value.is_array() { ARRAY } else { ALL };
        scalar_type(value).unwrap_or(other)
    });
    types.fold(0, |all, types| all | types)
}

/// The values the schema of one property writes out, itself or through
/// references.
fn property_values(schema: &Value, doc: &dyn Targets, hops: u8) -> Option<Values> {
    let map = schema.as_object()?;
    if map.contains_key("$ref") {
        let key = (bare_reference(map)?, hops.checked_sub(1)?);
        if let Some(known) = doc.known().values.borrow().get(&key) {
            return known.clone();
        }
        let found = property_values(&*doc.declared(&key.0)?, doc, key.1);
        let mut known = doc.known().values.borrow_mut();
        known.insert(key, found.clone());
        return found;
    }
    let values = written_values(written(map)?, TAG_VALUES_LIMIT)?;
    if map.get("nullable") == Some(&Value::Bool(true)) {
        return merged([&values, &[null()]], usize::MAX);
    }
    Some(values)
}

/// What `schema` accepts at most.
pub(crate) fn shape(schema: &Value, doc: &dyn Targets, hops: u8) -> Rc<Shape> {
    let map = match schema {
        Value::Bool(false) => {
            return Rc::new(Shape {
                types: 0,
                ..Shape::any()
            });
        }
        Value::Object(map) => map,
        _ => return Rc::new(Shape::any()),
    };
    if map.contains_key("$ref") {
        let target = || {
            let (name, left) = (bare_reference(map)?, hops.checked_sub(1)?);
            let key = (name, left);
            if let Some(known) = doc.known().shapes.borrow().get(&key) {
                return Some(Rc::clone(known));
            }
            let found = shape(&*doc.declared(&key.0)?, doc, left);
            doc.known()
                .shapes
                .borrow_mut()
                .insert(key, Rc::clone(&found));
            Some(found)
        };
        return target().unwrap_or_else(|| Rc::new(Shape::any()));
    }
    let nullable = map.get("nullable") == Some(&Value::Bool(true));
    let mut types = map
        .get("type")
        .map_or(ALL, |names| types_of_keyword(names).unwrap_or(ALL));
    let mut values = None;
    if let Some(written) = written(map) {
        types &= written_types(written);
        values = written_values(written, VALUES_LIMIT);
    }
    let mut tags = BTreeMap::new();
    let required: HashSet<&str> = map
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if let Some(Value::Object(properties)) = map.get("properties") {
        for (name, property) in properties {
            if let Some(values) = property_values(property, doc, hops) {
                let tag = Tag {
                    values,
                    required: required.contains(name.as_str()),
                };
                tags.insert(name.as_str().into(), tag);
            }
        }
    }
    let Some(left) = hops.checked_sub(1) else {
        return Rc::new(finish(types, values, tags, nullable));
    };
    // Every member of `allOf` holds, and so does one of each union.
    let mut meet = |other: &Shape| {
        types &= other.types;
        if values.as_ref().is_none_or(|own| {
            other
                .values
                .as_ref()
                .is_some_and(|more| more.len() < own.len())
        }) && other.values.is_some()
        {
            values.clone_from(&other.values);
        }
        for (name, tag) in other.tags.iter() {
            match tags.entry(name.clone()) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let required = tag.required || required.contains(&**name);
                    entry.insert(Tag {
                        values: Rc::clone(&tag.values),
                        required,
                    });
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().required |= tag.required;
                }
            }
        }
    };
    if let Some(Value::Array(members)) = map.get("allOf") {
        for member in members {
            meet(&shape(member, doc, left));
        }
    }
    for key in UNIONS {
        if let Some(Value::Array(members)) = map.get(key) {
            meet(&join(members.iter().map(|member| shape(member, doc, left))));
        }
    }
    Rc::new(finish(types, values, tags, nullable))
}

/// `shape`'s result: `nullable: true` accepts `null` whatever else is written
/// (Vimanam's reading of the keyword), and only so many properties are kept, the
/// ones that best tell schemas apart first.
fn finish(
    types: Types,
    values: Option<Values>,
    tags: BTreeMap<Rc<str>, Tag>,
    nullable: bool,
) -> Shape {
    let values = match values {
        Some(values) if nullable => merged([&values, &[null()]], usize::MAX),
        values => values,
    };
    let tags = if tags.len() <= TAGS_LIMIT {
        tags
    } else {
        let mut ranked: Vec<(Rc<str>, Tag)> = tags.into_iter().collect();
        ranked.sort_by_key(|(_, tag)| (!tag.required, tag.values.len() != 1));
        ranked.truncate(TAGS_LIMIT);
        ranked.into_iter().collect()
    };
    Shape {
        types: types | if nullable { NULL } else { 0 },
        values,
        tags: Rc::new(tags),
    }
}

/// What at least one of `shapes` accepts at most.
fn join(shapes: impl Iterator<Item = Rc<Shape>>) -> Shape {
    let mut types = 0;
    let mut values: Option<Values> = Some(Rc::default());
    let mut tags: Option<BTreeMap<Rc<str>, Tag>> = None;
    for shape in shapes {
        types |= shape.types;
        values = match (values, &shape.values) {
            (Some(all), Some(more)) => merged([&all, more], VALUES_LIMIT),
            _ => None,
        };
        // Tags are about objects only.
        if shape.types & OBJECT == 0 {
            continue;
        }
        tags = Some(match tags {
            None => (*shape.tags).clone(),
            Some(all) => all
                .into_iter()
                .filter_map(|(name, all)| {
                    let tag = shape.tags.get(&name)?;
                    let values = merged([&all.values, &tag.values], TAG_VALUES_LIMIT)?;
                    let required = all.required && tag.required;
                    Some((name, Tag { values, required }))
                })
                .collect(),
        });
    }
    Shape {
        types,
        values,
        tags: Rc::new(tags.unwrap_or_default()),
    }
}

/// [`isolated`] for the members of a `oneOf`. Past [`LIST_LIMIT`] any two of them
/// may overlap.
fn isolated_members(members: &[Value], doc: &dyn Targets) -> Vec<bool> {
    let mut left = LIST_LIMIT;
    let mut shapes = Vec::with_capacity(members.len());
    for member in members {
        let shape = shape(member, doc, HOPS);
        let tags = shape.tags.values().filter(|tag| tag.required);
        let written = shape.values.as_ref().map_or(0, |values| values.len())
            + tags.map(|tag| tag.values.len()).sum::<usize>();
        let Some(rest) = left.checked_sub(written) else {
            return vec![false; members.len()];
        };
        left = rest;
        shapes.push(shape);
    }
    isolated(&shapes)
}

/// For each member of a `oneOf`, whether it can be shown that no value it
/// matches is matched by another one: they accept different types, are written
/// out as different values, or are objects that all require one property with
/// different values. About linear in what the members write out.
fn isolated(shapes: &[Rc<Shape>]) -> Vec<bool> {
    let bits = || (0..7).map(|bit| 1 << bit);
    // Per type, the members that accept it, and those of them whose values are
    // not written out.
    let (mut accept, mut open) = ([0; 7], [0; 7]);
    let mut values: Vec<u64> = Vec::new();
    // Per property that a member must have: by how many, and with what values.
    let mut tagged: HashMap<&str, (usize, Vec<u64>)> = HashMap::new();
    for shape in shapes {
        for (at, bit) in bits().enumerate() {
            if shape.types & bit != 0 {
                accept[at] += 1;
                open[at] += usize::from(shape.values.is_none());
            }
        }
        values.extend(shape.values.iter().flat_map(|values| values.iter()));
        if shape.types & OBJECT != 0 {
            for (name, tag) in shape.tags.iter().filter(|(_, tag)| tag.required) {
                let (members, values) = tagged.entry(name).or_default();
                *members += 1;
                values.extend(tag.values.iter());
            }
        }
    }
    let objects = accept[OBJECT.trailing_zeros() as usize];
    tagged.retain(|_, (members, _)| *members == objects);
    // Each member writes a value once, and in order: runs a stable sort merges.
    values.sort();
    tagged.values_mut().for_each(|(_, values)| values.sort());
    let only_one = |all: &[u64], value: u64| {
        let at = all.partition_point(|other| *other < value);
        all.get(at + 1) != Some(&value)
    };
    let told_apart = |shape: &Shape| {
        shape.tags.iter().any(|(name, tag)| {
            tag.required
                && tagged.get(&**name).is_some_and(|(_, all)| {
                    let mut values = tag.values.iter();
                    values.all(|value| only_one(all, *value))
                })
        })
    };
    shapes
        .iter()
        .map(|shape| {
            bits().enumerate().all(|(at, bit)| {
                shape.types & bit == 0
                    || match &shape.values {
                        None => accept[at] == 1 || (bit == OBJECT && told_apart(shape)),
                        Some(_) => open[at] == 0,
                    }
            }) && shape
                .values
                .iter()
                .flat_map(|own| own.iter())
                .all(|value| only_one(&values, *value))
        })
        .collect()
}

// ── pairing ─────────────────────────────────────────────────────────────────

/// `{"allOf": [X]}` with nothing else that asserts is `X`.
fn unwrapped(schema: &Value) -> &Value {
    let mut schema = schema;
    while let Value::Object(map) = schema
        && let Some(Value::Array(members)) = map.get("allOf")
        && let [only] = members.as_slice()
        && map
            .keys()
            .all(|key| key == "allOf" || (is_assertion_free(key) && key != "format"))
    {
        schema = only;
    }
    schema
}

/// A text two schemas share only when they are the same but for annotations,
/// the order of their keys and sets, and the order of the members of their
/// unions.
fn text(schema: &Value, doc: &dyn Targets, out: &mut String) {
    let map = match schema {
        Value::Bool(true) => return out.push_str("{}"),
        Value::Bool(false) => return out.push_str("{\"not\":{}}"),
        Value::Object(map) => map,
        _ => return raw_text(schema, Reading::Data, doc, out),
    };
    let mut keys: Vec<&String> = map
        .keys()
        .filter(|key| !is_annotation(key) && !doc.is_idle(map, key))
        .collect();
    keys.sort_unstable();
    out.push('{');
    for key in keys {
        let value = &map[key.as_str()];
        out.push_str(&Value::String(key.clone()).to_string());
        out.push(':');
        match (key.as_str(), value) {
            ("properties" | "patternProperties", Value::Object(named)) => {
                let mut names: Vec<&String> = named.keys().collect();
                names.sort_unstable();
                out.push('{');
                for name in names {
                    out.push_str(&Value::String(name.clone()).to_string());
                    out.push(':');
                    text(&named[name.as_str()], doc, out);
                    out.push(',');
                }
                out.push('}');
            }
            ("items" | "additionalProperties" | "not", Value::Object(_) | Value::Bool(_)) => {
                text(value, doc, out);
            }
            ("allOf" | "anyOf" | "oneOf" | "prefixItems", Value::Array(members)) => {
                let mut texts: Vec<String> = members
                    .iter()
                    .map(|member| {
                        let mut out = String::new();
                        text(member, doc, &mut out);
                        out
                    })
                    .collect();
                if is_aligned_keyword(key) {
                    texts.sort_unstable();
                }
                list_text(&texts, out);
            }
            ("required" | "enum", Value::Array(members)) => {
                let mut texts: Vec<String> = members
                    .iter()
                    .map(|member| {
                        let mut out = String::new();
                        raw_text(member, Reading::Data, doc, &mut out);
                        out
                    })
                    .collect();
                texts.sort_unstable();
                list_text(&texts, out);
            }
            ("type", _) => {
                let mut value = value.clone();
                crate::utils::canonicalize_type_union(&mut value);
                raw_text(&value, Reading::Data, doc, out);
            }
            ("$ref", Value::String(reference)) => match reference_name(reference) {
                Some(name) => {
                    out.push_str("ref ");
                    out.push_str(&Value::String(name).to_string());
                }
                None => raw_text(value, Reading::Data, doc, out),
            },
            _ => raw_text(value, Reading::of(key), doc, out),
        }
        out.push(',');
    }
    out.push('}');
}

fn list_text(texts: &[String], out: &mut String) {
    out.push('[');
    for text in texts {
        out.push_str(text);
        out.push(',');
    }
    out.push(']');
}

/// JSON as it is read, with sorted keys.
fn raw_text(value: &Value, reading: Reading, doc: &dyn Targets, out: &mut String) {
    match value {
        Value::Object(map) => {
            let idle = |key: &String| reading == Reading::Schema && doc.is_idle(map, key);
            let mut keys: Vec<&String> = map.keys().filter(|key| !idle(key)).collect();
            keys.sort_unstable();
            out.push('{');
            for key in keys {
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                raw_text(&map[key.as_str()], reading.entry(key), doc, out);
                out.push(',');
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for item in items {
                raw_text(item, reading.item(), doc, out);
                out.push(',');
            }
            out.push(']');
        }
        _ => out.push_str(&value.to_string()),
    }
}

/// What a member is recognised by.
struct Marks {
    /// [`text`], as one member of `allOf` alone would have it.
    text: String,
    reference: Option<String>,
    /// The properties with one value, `""` for the member itself.
    tags: Vec<(Rc<str>, u64)>,
    /// By its hash: many members can refer to one schema with a long title.
    title: Option<u64>,
    /// `""` for `{"type": "null"}`, itself or through references.
    null: Option<String>,
}

/// The `title` of a schema, by its hash.
fn title(schema: &Value) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    schema.get("title")?.as_str()?.hash(&mut hasher);
    Some(hasher.finish())
}

impl Marks {
    fn of(schema: &Value, doc: &dyn Targets) -> Self {
        let null_type = denotes_null(schema, doc, HOPS).then(String::new);
        let schema = unwrapped(schema);
        let mut key = String::new();
        text(schema, doc, &mut key);
        let map = schema.as_object();
        let reference = map
            .and_then(|map| map.get("$ref"))
            .and_then(Value::as_str)
            .and_then(reference_name);
        let shape = shape(schema, doc, HOPS);
        let single = |values: &Values| match **values {
            [only] => Some(only),
            _ => None,
        };
        let own = shape
            .values
            .as_ref()
            .and_then(single)
            // Every `{"type": "null"}`-like member has the one value.
            .filter(|value| *value != null())
            .map(|value| (Rc::default(), value));
        let tags = shape
            .tags
            .iter()
            .filter_map(|(name, tag)| Some((Rc::clone(name), single(&tag.values)?)));
        let of_target = || {
            let name = reference.as_ref()?;
            if let Some(known) = doc.known().titles.borrow().get(name) {
                return *known;
            }
            let found = title(&*doc.declared(name)?);
            doc.known().titles.borrow_mut().insert(name.clone(), found);
            found
        };
        let title = title(schema).or_else(of_target);
        Marks {
            text: key,
            reference,
            tags: own.into_iter().chain(tags).collect(),
            title,
            null: null_type,
        }
    }
}

/// The member of `new` each member of `old` is paired with. In this order: the
/// same schema; a reference to the same component; `null`, written there or behind a
/// reference; the same value of the same property, or the same `title`, where one
/// member of each list has it; and then by position among the members left. `{"type": "null"}` is only paired with
/// another one: `null` coming or going is not a change of some other member.
/// Linear in the size of the lists.
fn pairs(old: &[Value], new: &[Value], docs: (&dyn Targets, &dyn Targets)) -> Vec<Option<usize>> {
    let left: Vec<Marks> = old.iter().map(|member| Marks::of(member, docs.0)).collect();
    let right: Vec<Marks> = new.iter().map(|member| Marks::of(member, docs.1)).collect();
    let mut found: Vec<Option<usize>> = vec![None; old.len()];
    let mut taken = vec![false; new.len()];
    // Paired in order, first with first.
    let in_order = |found: &mut Vec<Option<usize>>,
                    taken: &mut Vec<bool>,
                    key: fn(&Marks) -> Option<&String>| {
        let mut waiting: HashMap<&String, VecDeque<usize>> = HashMap::new();
        for (index, marks) in right.iter().enumerate() {
            if !taken[index]
                && let Some(key) = key(marks)
            {
                waiting.entry(key).or_default().push_back(index);
            }
        }
        for (index, marks) in left.iter().enumerate() {
            if found[index].is_none()
                && let Some(partner) = key(marks)
                    .and_then(|key| waiting.get_mut(key))
                    .and_then(VecDeque::pop_front)
            {
                found[index] = Some(partner);
                taken[partner] = true;
            }
        }
    };
    in_order(&mut found, &mut taken, |marks| Some(&marks.text));
    in_order(&mut found, &mut taken, |marks| marks.reference.as_ref());
    in_order(&mut found, &mut taken, |marks| marks.null.as_ref());
    // The one member of a list with a mark, `None` when several have it.
    fn holders<'m, M: Eq + Hash>(
        marks: &'m [Marks],
        of: fn(&'m Marks) -> Vec<M>,
    ) -> HashMap<M, Option<usize>> {
        let mut holders = HashMap::new();
        for (index, marks) in marks.iter().enumerate() {
            for mark in of(marks) {
                holders
                    .entry(mark)
                    .and_modify(|holder| *holder = None)
                    .or_insert(Some(index));
            }
        }
        holders
    }
    fn by_marks<'m, M: Eq + Hash>(
        (left, right): (&'m [Marks], &'m [Marks]),
        of: fn(&'m Marks) -> Vec<M>,
        (found, taken): (&mut [Option<usize>], &mut [bool]),
    ) {
        let (ours, theirs) = (holders(left, of), holders(right, of));
        for (index, marks) in left.iter().enumerate() {
            for mark in of(marks) {
                if found[index].is_none()
                    && ours[&mark].is_some()
                    && let Some(&Some(partner)) = theirs.get(&mark)
                    && !taken[partner]
                {
                    found[index] = Some(partner);
                    taken[partner] = true;
                }
            }
        }
    }
    let sides = (&*left, &*right);
    let tags = |marks: &Marks| marks.tags.clone();
    by_marks(sides, tags, (&mut found, &mut taken));
    let title = |marks: &Marks| marks.title.into_iter().collect();
    by_marks::<u64>(sides, title, (&mut found, &mut taken));
    let mut rest = (0..new.len()).filter(|&index| !taken[index] && right[index].null.is_none());
    for (index, marks) in left.iter().enumerate() {
        if found[index].is_none() && marks.null.is_none() {
            found[index] = rest.next();
        }
    }
    found
}

/// The members of both sides of the keyword `key`, or `None` when they say nothing
/// that comparing index by index does not. `whole` is the two schemas that hold the
/// lists.
fn align_list<'v>(
    key: &str,
    (old, new): (&'v [Value], &'v [Value]),
    whole: (&Map<String, Value>, &Map<String, Value>),
    docs: (&dyn Targets, &dyn Targets),
) -> Option<Members<'v>> {
    let same = old.len() == new.len() && old.iter().zip(new).all(|(a, b)| a == b);
    if same && key != "oneOf" {
        return None;
    }
    // A union without members is no valid schema, and tools do not agree on what
    // it accepts: the two are compared as they are, and reported whole.
    if key != "allOf" && old.is_empty() != new.is_empty() {
        return None;
    }
    let found = if same {
        (0..old.len()).map(Some).collect()
    } else {
        pairs(old, new, docs)
    };
    let one_of = key == "oneOf";
    let apart = |list: &[Value], doc: &dyn Targets| {
        if !one_of || list.len() < 2 {
            return vec![true; list.len()];
        }
        isolated_members(list, doc)
    };
    let (old_apart, new_apart) = (apart(old, docs.0), apart(new, docs.1));
    let plain = |(index, partner): (usize, &Option<usize>)| *partner == Some(index);
    if old.len() == new.len()
        && found.iter().enumerate().all(plain)
        && old_apart.iter().chain(&new_apart).all(|apart| *apart)
        // Where `null` is one of them, it matters that this was found out.
        && !(one_of && old.iter().chain(new).any(is_null_type))
    {
        return None;
    }
    let unpaired = Unpaired::new(key, whole, docs);
    let mut taken = vec![false; new.len()];
    let mut members = Members::new();
    // A member that is also written by the other side adds nothing to `anyOf` or
    // `allOf`.
    let texts = |list: &[Value], doc: &dyn Targets, alone: bool| -> HashSet<String> {
        if one_of || !alone {
            return HashSet::new();
        }
        let texts = list.iter().map(|member| {
            let mut out = String::new();
            text(member, doc, &mut out);
            out
        });
        texts.collect()
    };
    let repeated = |member: &Value, doc: &dyn Targets, others: &HashSet<String>| {
        let mut out = String::new();
        if !others.is_empty() {
            text(member, doc, &mut out);
        }
        others.contains(&out)
    };
    let new_texts = texts(new, docs.1, found.iter().any(Option::is_none));
    for (index, (member, partner)) in old.iter().zip(&found).enumerate() {
        match partner {
            Some(partner) => {
                taken[*partner] = true;
                let place = Member {
                    may_overlap: !(old_apart[index] && new_apart[*partner]),
                    ..Member::at(Place::Both(*partner))
                };
                members.push((place, Some(member), Some(&new[*partner])));
            }
            None if repeated(member, docs.0, &new_texts) => {}
            None => {
                let place = Member {
                    may_overlap: !old_apart[index],
                    ..Member::at(Place::Old(index))
                };
                members.push((unpaired.facts(place, member, true), Some(member), None));
            }
        }
    }
    let old_texts = texts(old, docs.0, taken.iter().any(|taken| !taken));
    for (index, member) in new.iter().enumerate() {
        if taken[index] || repeated(member, docs.1, &old_texts) {
            continue;
        }
        let place = Member {
            may_overlap: !new_apart[index],
            ..Member::at(Place::New(index))
        };
        members.push((unpaired.facts(place, member, false), None, Some(member)));
    }
    members.sort_unstable_by_key(|(member, ..)| *member);
    Some(members)
}

/// The lists both of two schema objects write, paired, by keyword.
pub(crate) fn paired_lists<'v>(
    old: &'v Map<String, Value>,
    new: &'v Map<String, Value>,
    docs: (&dyn Targets, &dyn Targets),
) -> Vec<(&'static str, Members<'v>)> {
    ["allOf", "anyOf", "oneOf"]
        .into_iter()
        .filter_map(|key| match (old.get(key), new.get(key)) {
            (Some(Value::Array(before)), Some(Value::Array(after))) => {
                Some((key, align_list(key, (before, after), (old, new), docs)?))
            }
            _ => None,
        })
        .collect()
}

#[cfg(any(test, feature = "openapi"))]
type Sides<'v> = (Cow<'v, Map<String, Value>>, Cow<'v, Map<String, Value>>);

/// Two schema objects with the lists both of them write aligned.
#[cfg(any(test, feature = "openapi"))]
pub(crate) fn align_lists<'v>(
    old: &'v Map<String, Value>,
    new: &'v Map<String, Value>,
    docs: (&dyn Targets, &dyn Targets),
) -> Sides<'v> {
    let (mut left, mut right) = (Cow::Borrowed(old), Cow::Borrowed(new));
    for (key, members) in paired_lists(old, new, docs) {
        for (side, of) in [
            (&mut left, (|entry| entry.1) as fn(&(_, _, _)) -> _),
            (&mut right, |entry| entry.2),
        ] {
            let list = members
                .iter()
                .filter_map(|entry| Some((entry.0.key(), Value::clone(of(entry)?))))
                .collect();
            side.to_mut().insert(key.to_owned(), Value::Object(list));
        }
    }
    (left, right)
}

/// The keyword of `union`'s that stands for the whole schema: its one `anyOf` or
/// `oneOf`, or an `allOf` with one member, beside which nothing asserts but
/// `nullable` and `discriminator`. Those are compared on their own.
fn whole_keyword(union: &Map<String, Value>, keys: &[&'static str]) -> Option<&'static str> {
    let key = *keys.iter().find(|key| union.contains_key(**key))?;
    let members = union.get(key)?.as_array()?;
    let fits = !members.is_empty() && (key != "allOf" || members.len() == 1);
    (fits
        && union.keys().all(|other| {
            other == key
                || matches!(other.as_str(), "nullable" | "discriminator")
                || is_assertion_free(other)
        }))
    .then_some(key)
}

/// Whether a schema that is a reference names a schema that is itself a union,
/// so that there are two lists to pair once it is expanded.
fn names_union(schema: &Value, doc: &dyn Targets, hops: u8) -> bool {
    let target = |schema: &Value| doc.declared(&bare_reference(unwrapped(schema).as_object()?)?);
    target(schema).is_some_and(|target| {
        UNIONS.iter().any(|key| target.get(key).is_some())
            || hops > 0 && names_union(&target, doc, hops - 1)
    })
}

/// A schema that became one member of a union, or was one: two schema objects of
/// which one is a union ([`whole_keyword`]) and the other has none, rewritten so
/// that the other one's keywords are compared with those of the member that
/// fits best, and the rest of the union counts as added or removed. `None` when
/// this is not such a pair.
pub(crate) fn align_collapsed(
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    docs: (&dyn Targets, &dyn Targets),
) -> Option<(Map<String, Value>, Map<String, Value>)> {
    let mentions = |map: &Map<String, Value>| map.keys().any(|key| is_aligned_keyword(key));
    if !(mentions(old) || mentions(new)) || is_never_object(old) || is_never_object(new) {
        return None;
    }
    let has_union = |map: &Map<String, Value>| UNIONS.iter().any(|key| map.contains_key(*key));
    // Which side is the union, and by which keyword. A union comes before an
    // `allOf` with one member, which it may hold.
    let side = |keys: &[&'static str]| {
        [(old, new, true), (new, old, false)].into_iter().find_map(
            |(union, plain, union_is_old)| {
                let key = whole_keyword(union, keys)?;
                let fits = !plain.contains_key(key) && (key == "allOf" || !has_union(plain));
                fits.then_some((key, union_is_old))
            },
        )
    };
    [side(&UNIONS), side(&["allOf"])]
        .into_iter()
        .flatten()
        .find_map(|(key, union_is_old)| collapse(old, new, docs, key, union_is_old))
}

/// [`align_collapsed`], given which side is the union and by which keyword.
fn collapse(
    old: &Map<String, Value>,
    new: &Map<String, Value>,
    docs: (&dyn Targets, &dyn Targets),
    key: &'static str,
    union_is_old: bool,
) -> Option<(Map<String, Value>, Map<String, Value>)> {
    let (union, plain) = if union_is_old { (old, new) } else { (new, old) };
    let (union_doc, plain_doc) = if union_is_old { docs } else { (docs.1, docs.0) };
    let members = union.get(key)?.as_array()?;
    let said = || {
        plain
            .iter()
            .filter(|(name, _)| !plain_doc.is_idle(plain, name))
    };

    // What `plain` says beside its constraints stays where it is.
    let outside = |name: &str, nullable_inside: bool| match name {
        "nullable" => !nullable_inside,
        "format" => union.contains_key("format"),
        name => is_assertion_free(name),
    };
    if !said().any(|(name, _)| name != "nullable" && !is_assertion_free(name)) {
        return None;
    }
    let inner = |nullable_inside: bool| -> Map<String, Value> {
        said()
            .filter(|(name, _)| !outside(name, nullable_inside))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    };
    // The whole schema, for its `title`.
    let mut whole = inner(true);
    if let Some(title) = plain.get("title") {
        whole.insert("title".to_owned(), title.clone());
    }
    let whole = Value::Object(whole);
    let chosen = best_member(&whole, members, (plain_doc, union_doc))?;
    // A union that is nullable itself decides that for the member too.
    let nullable_outside = union.get("nullable") == Some(&Value::Bool(true));
    let nullable_inside = !nullable_outside
        && unwrapped(&members[chosen])
            .as_object()
            .is_some_and(|member| {
                member.contains_key("nullable") && !union_doc.is_idle(member, "nullable")
            });

    let apart = if key == "oneOf" && members.len() > 1 {
        isolated_members(members, union_doc)
    } else {
        vec![true; members.len()]
    };
    let place = |index: usize| match (index == chosen, union_is_old) {
        (true, true) => Place::Whole,
        (true, false) => Place::Both(index),
        (false, true) => Place::Old(index),
        (false, false) => Place::New(index),
    };
    let unpaired = Unpaired::new(key, (old, new), docs);
    let (mut list, mut one) = (Map::new(), Map::new());
    for (index, member) in members.iter().enumerate() {
        let mut name = Member {
            may_overlap: !apart[index],
            ..Member::at(place(index))
        };
        if index != chosen {
            name = unpaired.facts(name, member, union_is_old);
        }
        let name = name.key();
        let mut member = member.clone();
        if index == chosen {
            one.insert(name.clone(), Value::Object(inner(nullable_inside)));
            if nullable_outside && let Value::Object(member) = &mut member {
                member.shift_remove("nullable");
            }
        }
        list.insert(name, member);
    }
    let mut wide: Map<String, Value> = union
        .iter()
        .filter(|(name, _)| *name != key && !union_doc.is_idle(union, name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    wide.insert(key.to_owned(), Value::Object(list));
    let mut narrow: Map<String, Value> = said()
        .filter(|(name, _)| outside(name, nullable_inside))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    narrow.insert(key.to_owned(), Value::Object(one));
    Some(if union_is_old {
        (wide, narrow)
    } else {
        (narrow, wide)
    })
}

/// The member of a union that the schema `whole` is compared with. By the marks
/// [`pairs`] uses; then the first that accepts the same types, then the first
/// that shares one, then the first, passing over `{"type": "null"}`. `None` when
/// `whole` names a union of its own, whose members are to be paired instead.
fn best_member(
    whole: &Value,
    members: &[Value],
    docs: (&dyn Targets, &dyn Targets),
) -> Option<usize> {
    if let [_] = members {
        return Some(0);
    }
    let own = Marks::of(whole, docs.0);
    // `nullable` stays outside unless the member writes it.
    let bare = match whole {
        Value::Object(map) if map.contains_key("nullable") => {
            let mut map = map.clone();
            map.shift_remove("nullable");
            Marks::of(&Value::Object(map), docs.0).text
        }
        _ => own.text.clone(),
    };
    let marks: Vec<Marks> = members
        .iter()
        .map(|member| Marks::of(member, docs.1))
        .collect();
    let first = |fits: &dyn Fn(&Marks) -> bool| marks.iter().position(fits);
    let only = |fits: &dyn Fn(&Marks) -> bool| {
        first(fits).filter(|_| marks.iter().filter(|marks| fits(marks)).count() == 1)
    };
    let marked = first(&|marks| marks.text == own.text)
        .or_else(|| first(&|marks| marks.text == bare))
        .or_else(|| first(&|marks| own.reference.is_some() && marks.reference == own.reference))
        .or_else(|| {
            own.tags
                .iter()
                .find_map(|tag| only(&|marks| marks.tags.contains(tag)))
        })
        .or_else(|| only(&|marks| own.title.is_some() && marks.title == own.title));
    if marked.is_some() {
        return marked;
    }
    if names_union(whole, docs.0, HOPS) {
        return None;
    }
    let types = shape(whole, docs.0, HOPS).types;
    let accepted: Vec<Types> = members
        .iter()
        .zip(&marks)
        .map(|member| {
            if member.1.null.is_some() {
                0
            } else {
                shape(member.0, docs.1, HOPS).types
            }
        })
        .collect();
    let first = |fits: &dyn Fn(Types) -> bool| accepted.iter().position(|types| fits(*types));
    first(&|accepted| accepted == types)
        .or_else(|| first(&|accepted| accepted & types != 0))
        .or_else(|| marks.iter().position(|marks| marks.null.is_none()))
        .or(Some(0))
}

// ── whole schemas ───────────────────────────────────────────────────────────

/// Two schemas as written, aligned at every schema position, for a comparison
/// that follows no reference.
#[cfg(feature = "openapi")]
pub(crate) fn align_schemas<'v>(
    old: &'v Value,
    new: &'v Value,
    docs: (&dyn Targets, &dyn Targets),
) -> (Cow<'v, Value>, Cow<'v, Value>) {
    fn holds_list(value: &Value) -> bool {
        match value {
            Value::Object(map) => {
                map.keys().any(|key| is_aligned_keyword(key)) || map.values().any(holds_list)
            }
            Value::Array(items) => items.iter().any(holds_list),
            _ => false,
        }
    }
    if old == new || !(holds_list(old) || holds_list(new)) {
        return (Cow::Borrowed(old), Cow::Borrowed(new));
    }
    let (mut left, mut right) = (old.clone(), new.clone());
    align_schema(&mut left, &mut right, docs);
    (Cow::Owned(left), Cow::Owned(right))
}

#[cfg(feature = "openapi")]
fn align_schema(old: &mut Value, new: &mut Value, docs: (&dyn Targets, &dyn Targets)) {
    let (Value::Object(left), Value::Object(right)) = (old, new) else {
        return;
    };
    // Reported whole, or not at all.
    if is_never_object(left) || is_never_object(right) {
        return;
    }
    if let Some(sides) = align_collapsed(left, right, docs) {
        (*left, *right) = sides;
    } else if left.keys().any(|key| is_aligned_keyword(key)) {
        let (before, after) = align_lists(left, right, docs);
        if let (Cow::Owned(before), Cow::Owned(after)) = (before, after) {
            (*left, *right) = (before, after);
        }
    }
    let keys: Vec<String> = left
        .keys()
        .filter(|key| right.contains_key(*key))
        .cloned()
        .collect();
    for key in keys {
        let (Some(a), Some(b)) = (left.get_mut(&key), right.get_mut(&key)) else {
            continue;
        };
        let mut both = |a: &mut Value, b: &mut Value| align_schema(a, b, docs);
        match (key.as_str(), a, b) {
            ("items" | "additionalProperties" | "not", a, b) => both(a, b),
            ("prefixItems", Value::Array(a), Value::Array(b)) => {
                a.iter_mut().zip(b).for_each(|(a, b)| both(a, b));
            }
            (key, a, b) if is_aligned_keyword(key) => match (a, b) {
                (Value::Array(a), Value::Array(b)) => {
                    a.iter_mut().zip(b).for_each(|(a, b)| both(a, b));
                }
                (Value::Object(a), Value::Object(b)) => shared(a, b, &mut both),
                _ => {}
            },
            ("properties" | "patternProperties", Value::Object(a), Value::Object(b)) => {
                shared(a, b, &mut both);
            }
            _ => {}
        }
    }
}

#[cfg(feature = "openapi")]
fn shared(
    old: &mut Map<String, Value>,
    new: &mut Map<String, Value>,
    both: &mut dyn FnMut(&mut Value, &mut Value),
) {
    for (key, a) in old.iter_mut() {
        if let Some(b) = new.get_mut(key) {
            both(a, b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use says::{Declares, says};
    use serde_json::json;

    /// A document that declares `0`.
    pub(super) struct Doc(Value, Known);

    impl Doc {
        pub(super) fn new(schemas: Value) -> Self {
            Doc(schemas, Known::default())
        }
    }

    impl Targets for Doc {
        fn declared(&self, name: &str) -> Option<Rc<Value>> {
            self.0.get(name).cloned().map(Rc::new)
        }
        fn known(&self) -> &Known {
            &self.1
        }
        fn unevaluated(&self) -> Unevaluated {
            Unevaluated::UNKNOWN
        }
    }

    pub(super) fn r(name: &str) -> Value {
        json!({"$ref": format!("#/components/schemas/{name}")})
    }

    fn list(value: &Value) -> &[Value] {
        value.as_array().unwrap()
    }

    fn paired(old: Value, new: Value, schemas: Value) -> Vec<Option<usize>> {
        let doc = Doc::new(schemas);
        pairs(list(&old), list(&new), (&doc, &doc))
    }

    fn apart(members: Value, schemas: Value) -> Vec<bool> {
        isolated_members(list(&members), &Doc::new(schemas))
    }

    #[test]
    fn a_member_key_says_what_it_was_made_of() {
        let places = [
            Place::Whole,
            Place::Both(0),
            Place::Both(2),
            Place::Both(10),
            Place::Old(3),
            Place::New(1),
        ];
        let mut keys = Vec::new();
        for place in places {
            for found in 0..1 << 6 {
                let mut member = Member::at(place);
                for (at, (_, holds)) in member.findings().into_iter().enumerate() {
                    *holds = found & (1 << at) != 0;
                }
                assert_eq!(Member::of(&member.key()), Some(member));
                keys.push((member.key(), place));
            }
        }
        // The order of the keys is the order of the members.
        let mut sorted = keys.clone();
        sorted.sort();
        assert!(sorted.is_sorted_by_key(|(_, place)| place), "{sorted:?}");
        for other in [
            "",
            "0",
            "a",
            "\0",
            "\x001",
            "\x004000000000",
            "\x00100000000z",
            "\x001000000000z",
            "\x001000000000oo",
            "\x001000000000po",
        ] {
            assert_eq!(Member::of(other), None, "{other:?}");
        }
    }

    #[test]
    fn only_a_list_of_members_is_an_aligned_list() {
        let key = Member::at(Place::Both(0)).key();
        let mut map = Map::new();
        map.insert(key, json!({}));
        let list = Value::Object(map.clone());
        assert!(aligned("anyOf", &list).is_some());
        assert!(aligned("prefixItems", &list).is_none());
        map.insert("type".into(), json!("string"));
        assert!(aligned("anyOf", &Value::Object(map)).is_none());
        // Not a list at all, as a document may write it.
        assert!(aligned("anyOf", &json!({})).is_none());
        assert!(aligned_pair("anyOf", &json!({}), &json!({})).is_none());
        assert!(aligned_pair("anyOf", &json!({}), &list).is_some());
        assert!(aligned_pair("anyOf", &json!({"type": "string"}), &list).is_none());
    }

    #[test]
    fn members_are_paired_by_what_they_have_in_common() {
        let none = json!({});
        let object = |name: &str, schema: Value| json!({"properties": {name: schema}});
        // The same schema, whatever its order and annotations.
        assert_eq!(
            paired(
                json!([{"type": "string", "maxLength": 1, "description": "x"}, {"enum": [1]}]),
                json!([{"enum": [1]}, {"maxLength": 1, "type": "string"}]),
                none.clone(),
            ),
            [Some(1), Some(0)]
        );
        // Also where another one has the place.
        assert_eq!(
            paired(
                json!([{"type": "string", "description": "x"}, {"type": "integer"}]),
                json!([{"type": "number"}, {"type": "string", "x-y": 1}]),
                none.clone(),
            ),
            [Some(1), Some(0)]
        );
        // The first of two that are the same goes with the first.
        let s = json!({"type": "string"});
        assert_eq!(
            paired(json!([s, s]), json!([s, s, s]), none.clone()),
            [Some(0), Some(1)]
        );
        // The same schema comes before a reference, and that before position.
        assert_eq!(
            paired(
                json!([{"$ref": "#/components/schemas/A", "nullable": true}, r("A")]),
                json!([r("A"), {"$ref": "#/components/schemas/A", "minLength": 1}]),
                none.clone(),
            ),
            [Some(1), Some(0)]
        );
        // `allOf` with one member is that member.
        assert_eq!(
            paired(
                json!([s, {"allOf": [r("A")]}]),
                json!([{"$ref": "#/components/schemas/A", "nullable": true}, {"type": "number"}]),
                none.clone(),
            ),
            [Some(1), Some(0)]
        );
        // A constant is one value, however it is written.
        let tagged = |value: Value, more: &str| json!({"properties": {"k": value, more: {}}});
        for (a, b) in [
            (json!({"const": 1}), json!({"const": 1.0})),
            (json!({"enum": ["a"]}), json!({"const": "a"})),
            (json!({"const": "a"}), r("A")),
            (json!({"const": 0}), json!({"const": -0.0})),
        ] {
            assert_eq!(
                paired(
                    json!([{"type": "boolean"}, tagged(a, "x")]),
                    json!([tagged(b, "y"), {"type": "number"}]),
                    json!({"A": {"const": "a"}}),
                ),
                [Some(1), Some(0)]
            );
        }
        // Not where the values differ, or two members have it.
        let b = json!({"const": "b"});
        assert_eq!(
            paired(
                json!([tagged(json!({"const": "a"}), "x"), tagged(b.clone(), "x")]),
                json!([tagged(b.clone(), "y"), tagged(b.clone(), "z")]),
                none.clone(),
            ),
            [Some(0), Some(1)]
        );
        // A value at another property is another mark.
        assert_eq!(
            paired(
                json!([{"type": "boolean"}, object("k", b.clone())]),
                json!([object("l", b.clone()), {"type": "number"}]),
                none.clone(),
            ),
            [Some(0), Some(1)]
        );
        // A title, also of the component a member names.
        assert_eq!(
            paired(
                json!([s, {"title": "T", "type": "object"}]),
                json!([r("A"), {"type": "number"}]),
                json!({"A": {"title": "T", "type": "object", "minProperties": 1}}),
            ),
            [Some(1), Some(0)]
        );
        // `null` is paired with `null` or with nothing.
        let nil = json!({"type": "null"});
        assert_eq!(
            paired(
                json!([nil, s]),
                json!([{"type": "number"}, {"type": "integer"}]),
                none.clone()
            ),
            [None, Some(0)]
        );
        assert_eq!(
            paired(json!([s, nil]), json!([nil]), none.clone()),
            [None, Some(0)]
        );
        // The rest by position.
        assert_eq!(
            paired(
                json!([{"minLength": 1}, s, {"minLength": 2}]),
                json!([s, {"minLength": 3}]),
                none,
            ),
            [Some(1), Some(0), None]
        );
    }

    #[test]
    fn members_that_overlap_nothing() {
        let none = json!({});
        let both = |a: Value, b: Value| apart(json!([a, b]), json!({"S": {"type": "string"}}));
        let apart_ = |a, b| assert_eq!(both(a, b), [true, true]);
        let overlap = |a, b| assert_eq!(both(a, b), [false, false]);
        apart_(json!({"type": "string"}), json!({"type": "integer"}));
        apart_(json!({"type": "string"}), json!({"type": "null"}));
        apart_(r("S"), json!({"type": "integer"}));
        overlap(json!({"type": "integer"}), json!({"type": "number"}));
        overlap(json!({"type": "string"}), json!({}));
        overlap(r("S"), json!({"type": "string"}));
        // A component that is not declared may be anything.
        overlap(r("Gone"), json!({"type": "integer"}));
        // `nullable` adds a type.
        overlap(
            json!({"type": "string", "nullable": true}),
            json!({"type": "integer", "nullable": true}),
        );
        overlap(
            json!({"enum": ["a"], "nullable": true}),
            json!({"type": "null"}),
        );
        overlap(
            json!({"enum": ["a"], "nullable": true}),
            json!({"enum": ["b"], "nullable": true}),
        );
        // Values that are written out.
        apart_(json!({"enum": ["a", "b"]}), json!({"const": "c"}));
        apart_(json!({"const": 1}), json!({"const": 2}));
        apart_(json!({"const": 1.5}), json!({"type": "integer"}));
        apart_(json!({"const": "1"}), json!({"const": 1}));
        overlap(json!({"enum": ["a", "b"]}), json!({"const": "b"}));
        overlap(json!({"const": 1}), json!({"const": 1.0}));
        overlap(json!({"const": "a"}), json!({"type": "string"}));
        overlap(json!({"const": {"a": 1}}), json!({"const": {"a": 2}}));
        overlap(json!({"const": [1]}), json!({"type": "array"}));
        // An object may stand for the value that a reference names.
        overlap(json!({"const": r("S")}), json!({"type": "string"}));
        // A required property with different values.
        let tagged = |value: &str, required: Value| json!({"type": "object", "required": required, "properties": {"k": {"const": value}}});
        apart_(tagged("a", json!(["k"])), tagged("b", json!(["k"])));
        overlap(tagged("a", json!(["k"])), tagged("b", json!([])));
        overlap(tagged("a", json!(["k"])), tagged("a", json!(["k"])));
        overlap(tagged("a", json!(["k"])), json!({"type": "object"}));
        let nullable = |value: &str| json!({"type": "object", "required": ["k"], "properties": {"k": {"const": value, "nullable": true}}});
        apart_(nullable("a"), tagged("b", json!(["k"])));
        overlap(nullable("a"), nullable("b"));
        // Not every type is an object: `k` is only about those.
        overlap(
            json!({"required": ["k"], "properties": {"k": {"const": "a"}}}),
            json!({"required": ["k"], "properties": {"k": {"const": "b"}}}),
        );
        // Inherited, and in a nested union.
        apart_(
            json!({"allOf": [tagged("a", json!(["k"])), {"minProperties": 2}]}),
            json!({"oneOf": [tagged("b", json!(["k"])), tagged("c", json!(["k"]))]}),
        );
        overlap(
            json!({"allOf": [tagged("a", json!(["k"])), {"minProperties": 2}]}),
            json!({"oneOf": [tagged("b", json!(["k"])), tagged("a", json!(["k"]))]}),
        );
        overlap(
            json!({"oneOf": [tagged("b", json!(["k"])), tagged("c", json!([]))]}),
            tagged("a", json!(["k"])),
        );
        overlap(
            json!({"oneOf": [tagged("b", json!(["k"])), {"type": "object"}]}),
            tagged("a", json!(["k"])),
        );
        // Nothing is accepted by `false`.
        apart_(json!(false), json!({}));
        apart_(json!({"type": "string"}), json!({"enum": [1, 2]}));
        // One of three may overlap nothing while the other two overlap.
        let three = json!([{"type": "string"}, {"type": "integer"}, {"type": "number"}]);
        assert_eq!(apart(three, none.clone()), [true, false, false]);
        assert_eq!(
            apart(
                json!([{"const": "a"}, {"const": "b"}, {"enum": ["b", "c"]}]),
                none
            ),
            [true, false, false]
        );
    }

    /// Past every limit a member may overlap another one.
    #[test]
    fn past_a_limit_members_may_overlap() {
        let none = || json!({});
        let words =
            |of: &str, count: usize| (0..count).map(|at| format!("{of}{at}")).collect::<Vec<_>>();
        let sized =
            |count: usize| json!([{"enum": words("a", count)}, {"enum": words("b", count)}]);
        assert_eq!(apart(sized(VALUES_LIMIT), none()), [true, true]);
        assert_eq!(apart(sized(VALUES_LIMIT + 1), none()), [false, false]);
        let tagged = |of: &str, count: usize| json!({"type": "object", "required": ["k"], "properties": {"k": {"enum": words(of, count)}}});
        let sized = |count: usize| json!([tagged("a", count), tagged("b", count)]);
        assert_eq!(apart(sized(TAG_VALUES_LIMIT), none()), [true, true]);
        assert_eq!(apart(sized(TAG_VALUES_LIMIT + 1), none()), [false, false]);
        // References, each by how many are still followed: a chain that is just
        // too long is not known by the answer for its shorter end, or the reverse.
        let chain: Map<String, Value> = (0..12)
            .map(|at| (format!("C{at}"), r(&format!("C{}", at + 1))))
            .chain([("C12".to_owned(), json!({"type": "string"}))])
            .collect();
        let number = json!({"type": "number"});
        for order in [[12, 7, 6, 3], [3, 6, 7, 12]] {
            let doc = Doc::new(Value::Object(chain.clone()));
            for at in order {
                let members = [r(&format!("C{at}")), number.clone()];
                let expected = 12 - at < usize::from(HOPS);
                assert_eq!(isolated_members(&members, &doc), [expected; 2], "C{at}");
                let said = says(&r(&format!("C{at}")), &doc, HOPS).properties;
                assert_eq!(said == Declares::Nothing, expected, "C{at}");
            }
        }
        // A list with more values than are looked at together.
        let member = |of: usize| {
            let values = json!({"enum": words(&format!("{of}-"), TAG_VALUES_LIMIT)});
            let names = (0..TAGS_LIMIT).map(|at| format!("k{at}"));
            let properties: Map<String, Value> =
                names.clone().map(|name| (name, values.clone())).collect();
            json!({"type": "object", "required": names.collect::<Vec<_>>(), "properties": properties})
        };
        let count = LIST_LIMIT / (TAGS_LIMIT * TAG_VALUES_LIMIT);
        let mut members: Vec<Value> = (0..count).map(member).collect();
        assert_eq!(apart(json!(members), none()), vec![true; count]);
        members.push(member(count));
        assert_eq!(apart(json!(members), none()), vec![false; count + 1]);
    }

    /// Of many properties, those that best tell schemas apart are kept.
    #[test]
    fn a_discriminating_property_is_found_among_many() {
        let member = |kind: &str| {
            let mut properties: Map<String, Value> = (0..2 * TAGS_LIMIT)
                .map(|at| (format!("a{at}"), json!({"enum": ["x", "y"]})))
                .collect();
            properties.insert("z".into(), json!({"const": kind}));
            json!({"type": "object", "required": ["z"], "properties": properties})
        };
        let list = json!([member("a"), member("b")]);
        assert_eq!(apart(list, json!({})), [true, true]);
        let list = json!([member("a"), member("a")]);
        assert_eq!(apart(list, json!({})), [false, false]);
    }

    #[test]
    fn what_a_member_of_all_of_says_about_properties() {
        let doc = Doc::new(json!({
            "O": {"type": "object", "properties": {"a": {}}},
            "Loop": {"allOf": [r("Loop")]},
        }));
        let says = |schema: Value| match says(&schema, &doc, HOPS).properties {
            Declares::Nothing => "nothing",
            Declares::OnlyOptional => "only optional",
            Declares::Some => "some",
        };
        for (schema, expected) in [
            (json!(true), "nothing"),
            (json!({"type": "object"}), "nothing"),
            (json!({"type": "object", "properties": {}}), "nothing"),
            (json!({"required": ["a"]}), "nothing"),
            (json!({"additionalProperties": false}), "nothing"),
            (json!({"properties": {"a": {}}}), "only optional"),
            (json!({"patternProperties": {"a": {}}}), "only optional"),
            (
                json!({"properties": {"a": {}}, "required": []}),
                "only optional",
            ),
            (
                json!({"properties": {"a": {}}, "description": "d"}),
                "only optional",
            ),
            (r("O"), "only optional"),
            (json!({"allOf": [r("O")]}), "only optional"),
            (json!({"properties": {"a": {}}, "required": ["a"]}), "some"),
            (json!({"properties": {"a": {}}, "minProperties": 1}), "some"),
            (json!({"properties": {"a": {}}, "type": "string"}), "some"),
            (
                json!({"properties": {"a": {}}, "additionalProperties": false}),
                "some",
            ),
            (json!({"additionalProperties": {}}), "some"),
            (json!({"allOf": [r("O"), {"required": ["a"]}]}), "some"),
            (json!({"anyOf": [r("O")]}), "some"),
            (json!({"if": r("O")}), "some"),
            (json!({"then": r("O"), "if": {}}), "some"),
            (json!({"else": r("O")}), "some"),
            (json!({"dependentSchemas": {"a": r("O")}}), "some"),
            (
                json!({"dependentSchemas": {"a": {"required": ["b"]}}}),
                "nothing",
            ),
            (json!({"unevaluatedProperties": {}}), "some"),
            (json!({"unevaluatedProperties": false}), "nothing"),
            (json!({"not": r("O")}), "nothing"),
            (json!({"$defs": {"a": r("O")}}), "nothing"),
            (json!({"$dynamicRef": "#x"}), "some"),
            (json!({"somethingNew": true}), "some"),
            // Not known.
            (r("Gone"), "some"),
            (r("Loop"), "some"),
            (
                json!({"$ref": "#/components/schemas/O", "required": ["a"]}),
                "some",
            ),
        ] {
            assert_eq!(says(schema.clone()), expected, "{schema}");
        }
    }

    #[test]
    fn the_member_a_schema_became() {
        let doc = Doc::new(json!({
            "A": {"type": "object"},
            "U": {"anyOf": [{"type": "string"}, {"type": "number"}]},
        }));
        let best = |whole: Value, members: Value| best_member(&whole, list(&members), (&doc, &doc));
        let nil = json!({"type": "null"});
        let string = json!({"type": "string"});
        assert_eq!(best(string.clone(), json!([nil, string])), Some(1));
        // The same schema before one that only has the same type, and a reference
        // before either.
        let long = json!({"type": "string", "minLength": 9});
        assert_eq!(best(long.clone(), json!([string, long])), Some(1));
        let edited = json!({"$ref": "#/components/schemas/A", "minProperties": 1});
        assert_eq!(best(edited, json!([{"type": "object"}, r("A")])), Some(1));
        // `nullable` may have stayed outside.
        let nullable = json!({"type": "string", "minLength": 9, "nullable": true});
        assert_eq!(best(nullable, json!([string, long])), Some(1));
        // The only member with the same constant or title.
        let tagged = |more: &str| json!({"properties": {"k": {"const": "a"}, more: {}}});
        assert_eq!(best(tagged("x"), json!([{}, tagged("y")])), Some(1));
        assert_eq!(
            best(tagged("x"), json!([{}, tagged("y"), tagged("z")])),
            Some(0)
        );
        let titled = |more: &str| json!({"title": "T", "properties": {more: {}}});
        assert_eq!(best(titled("x"), json!([{}, titled("y")])), Some(1));
        // The same types, then a type in common, then any but `null`.
        let integer = json!({"type": "integer", "minimum": 1});
        let number = json!({"type": "number"});
        assert_eq!(
            best(integer.clone(), json!([number, {"type": "integer"}])),
            Some(1)
        );
        assert_eq!(best(integer.clone(), json!([string, number])), Some(1));
        assert_eq!(best(integer, json!([nil, string])), Some(1));
        assert_eq!(best(string.clone(), json!([nil])), Some(0));
        // A union of its own is not one member, unless a member is that union.
        assert_eq!(best(r("U"), json!([string, nil])), None);
        assert_eq!(best(r("U"), json!([nil, r("U")])), Some(1));
    }
}
