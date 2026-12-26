//! `SourceNode`: a source document as written, borrowed from its text.

use std::borrow::Cow;
use std::fmt;

use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, Serializer};
use serde_json::{Number, Value};

/// The key serde_json spells a number under when it keeps its digits
/// (`arbitrary_precision`).
const NUMBER_TOKEN: &str = "$serde_json::private::Number";

/// The same tree [`Value`] would hold, for reading a large document once: its
/// strings borrow from the text and its objects are sorted lists, so building
/// and freeing it costs a fraction of what a `Value` does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SourceNode<'a> {
    Null,
    Bool(bool),
    Number(Number),
    String(Cow<'a, str>),
    Array(Vec<SourceNode<'a>>),
    Object(SourceObject<'a>),
}

/// The members of an object, sorted by key, each key once.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SourceObject<'a>(Vec<(Cow<'a, str>, SourceNode<'a>)>);

impl<'a> SourceObject<'a> {
    /// Keeps the last of several members with the same key, as `Value` does.
    fn new(mut members: Vec<(Cow<'a, str>, SourceNode<'a>)>) -> Self {
        if !members.is_sorted_by(|a, b| a.0 < b.0) {
            members.reverse();
            members.sort_by(|a, b| a.0.cmp(&b.0));
            members.dedup_by(|later, first| later.0 == first.0);
        }
        SourceObject(members)
    }

    pub(crate) fn get(&self, key: &str) -> Option<&SourceNode<'a>> {
        let at = self.0.binary_search_by(|(name, _)| (**name).cmp(key));
        Some(&self.0[at.ok()?].1)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &SourceNode<'a>)> {
        self.0.iter().map(|(key, value)| (&**key, value))
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &SourceNode<'a>> {
        self.0.iter().map(|(_, value)| value)
    }
}

impl<'a> SourceNode<'a> {
    pub(crate) fn as_object(&self) -> Option<&SourceObject<'a>> {
        match self {
            SourceNode::Object(object) => Some(object),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            SourceNode::String(text) => Some(text),
            _ => None,
        }
    }

    /// The same tree as a [`Value`]; `None` when it holds more than `budget`
    /// values, which it is charged for.
    #[cfg_attr(not(feature = "openapi"), allow(dead_code))]
    pub(crate) fn to_value(&self, budget: &mut usize) -> Option<Value> {
        *budget = budget.checked_sub(1)?;
        Some(match self {
            SourceNode::Null => Value::Null,
            SourceNode::Bool(value) => (*value).into(),
            SourceNode::Number(number) => Value::Number(number.clone()),
            SourceNode::String(text) => (&**text).into(),
            SourceNode::Array(items) => items
                .iter()
                .map(|item| item.to_value(budget))
                .collect::<Option<Vec<_>>>()?
                .into(),
            SourceNode::Object(object) => object
                .iter()
                .map(|(key, value)| Some((key.to_owned(), value.to_value(budget)?)))
                .collect::<Option<serde_json::Map<_, _>>>()?
                .into(),
        })
    }

    /// The member `key` of an object.
    pub(crate) fn get(&self, key: &str) -> Option<&SourceNode<'a>> {
        self.as_object()?.get(key)
    }

    /// [`Value::pointer`].
    pub(crate) fn pointer(&self, pointer: &str) -> Option<&SourceNode<'a>> {
        self.walk(pointer, |index| {
            !index.starts_with('+') && (index == "0" || !index.starts_with('0'))
        })
    }

    /// [`crate::utils::lookup_component`].
    pub(crate) fn lookup_component(&self, reference: &str) -> Option<&SourceNode<'a>> {
        let lookup = |reference: &str| {
            let pointer = reference.strip_prefix('#').filter(|at| !at.is_empty())?;
            self.walk(pointer, |_| true)
        };
        lookup(reference).or_else(|| lookup(&crate::utils::percent_decoded(reference)?))
    }

    fn walk(&self, pointer: &str, is_index: fn(&str) -> bool) -> Option<&SourceNode<'a>> {
        if pointer.is_empty() {
            return Some(self);
        }
        pointer
            .strip_prefix('/')?
            .split('/')
            .map(crate::utils::decode_json_pointer_token)
            .try_fold(self, |node, token| match node {
                SourceNode::Object(object) => object.get(&token),
                SourceNode::Array(items) if is_index(&token) => {
                    items.get(token.parse::<usize>().ok()?)
                }
                _ => None,
            })
    }
}

impl PartialEq<Value> for SourceNode<'_> {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (SourceNode::Null, Value::Null) => true,
            (SourceNode::Bool(a), Value::Bool(b)) => a == b,
            (SourceNode::Number(a), Value::Number(b)) => a == b,
            (SourceNode::String(a), Value::String(b)) => a == b,
            (SourceNode::Array(a), Value::Array(b)) => a == b,
            (SourceNode::Object(a), Value::Object(b)) => {
                a.0.len() == b.len()
                    && a.iter()
                        .all(|(key, value)| b.get(key).is_some_and(|other| value == other))
            }
            _ => false,
        }
    }
}

/// So the one reference scan (`diff::references`) reads a source as well.
impl Serialize for SourceNode<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            SourceNode::Null => serializer.serialize_unit(),
            SourceNode::Bool(value) => serializer.serialize_bool(*value),
            SourceNode::Number(number) => number.serialize(serializer),
            SourceNode::String(text) => serializer.serialize_str(text),
            SourceNode::Array(items) => serializer.collect_seq(items),
            SourceNode::Object(object) => serializer.collect_map(object.iter()),
        }
    }
}

/// An object key or a string, borrowed when the text spells it out.
struct Text<'de>(Cow<'de, str>);

impl<'de> Deserialize<'de> for Text<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TextVisitor;

        impl<'de> Visitor<'de> for TextVisitor {
            type Value = Text<'de>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a string key")
            }

            fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
                Ok(Text(Cow::Borrowed(text)))
            }

            fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
                Ok(Text(Cow::Owned(text.to_owned())))
            }

            fn visit_string<E>(self, text: String) -> Result<Self::Value, E> {
                Ok(Text(Cow::Owned(text)))
            }
        }

        deserializer.deserialize_str(TextVisitor)
    }
}

/// Accepts exactly what `Value` accepts.
impl<'de> Deserialize<'de> for SourceNode<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NodeVisitor;

        /// A number of a width only `Number` itself reads.
        fn wide<'de, E: Error>(
            number: impl Deserializer<'de, Error = E>,
        ) -> Result<SourceNode<'de>, E> {
            Number::deserialize(number).map(SourceNode::Number)
        }

        impl<'de> Visitor<'de> for NodeVisitor {
            type Value = SourceNode<'de>;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("any valid JSON value")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
                Ok(SourceNode::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
                Ok(SourceNode::Number(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
                Ok(SourceNode::Number(value.into()))
            }

            fn visit_i128<E: Error>(self, value: i128) -> Result<Self::Value, E> {
                wide(serde::de::value::I128Deserializer::new(value))
            }

            fn visit_u128<E: Error>(self, value: u128) -> Result<Self::Value, E> {
                wide(serde::de::value::U128Deserializer::new(value))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
                Ok(Number::from_f64(value).map_or(SourceNode::Null, SourceNode::Number))
            }

            fn visit_borrowed_str<E>(self, text: &'de str) -> Result<Self::Value, E> {
                Ok(SourceNode::String(Cow::Borrowed(text)))
            }

            fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
                Ok(SourceNode::String(Cow::Owned(text.to_owned())))
            }

            fn visit_string<E>(self, text: String) -> Result<Self::Value, E> {
                Ok(SourceNode::String(Cow::Owned(text)))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(SourceNode::Null)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(SourceNode::Null)
            }

            fn visit_some<D: Deserializer<'de>>(self, value: D) -> Result<Self::Value, D::Error> {
                Deserialize::deserialize(value)
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut items = Vec::new();
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                Ok(SourceNode::Array(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut members = Vec::new();
                while let Some(Text(key)) = map.next_key()? {
                    if members.is_empty() && key == NUMBER_TOKEN {
                        let Text(digits) = map.next_value()?;
                        let number = digits.parse().map_err(A::Error::custom)?;
                        return Ok(SourceNode::Number(number));
                    }
                    members.push((key, map.next_value()?));
                }
                Ok(SourceNode::Object(SourceObject::new(members)))
            }
        }

        deserializer.deserialize_any(NodeVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads `text` as a [`SourceNode`] and as the [`Value`] it stands in for.
    fn both(text: &str) -> (Option<SourceNode<'_>>, Option<Value>) {
        (
            serde_json::from_str(text).ok(),
            serde_json::from_str(text).ok(),
        )
    }

    #[test]
    fn a_node_is_the_value_the_same_text_holds() {
        for text in [
            r#"{"b": [1, -2, 3.50, 1e400, 123456789012345678901234567890], "a": null, "c": true}"#,
            r#"{"a": 1, "b": 2, "a": {"z": 1, "y": [], "z": {}}}"#,
            r#"{"\u0061\n": "tab\t \ud83d\ude00", "": {"/": "~"}}"#,
            r#"{"$serde_json::private::Number": "12"}"#,
            r#"{"a": 1, "$serde_json::private::Number": "12"}"#,
            "[]",
            r#""text""#,
        ] {
            let (node, value) = both(text);
            let (node, value) = (node.expect(text), value.expect(text));
            assert_eq!(node, value, "{text}");
            assert_eq!(serde_json::to_value(&node).unwrap(), value, "{text}");
        }
        for text in [
            "{",
            r#"{"a": 1,}"#,
            r#"{"$serde_json::private::Number": "x"}"#,
            r#"{"$serde_json::private::Number": {}}"#,
            "[1] 2",
            &"[".repeat(200),
        ] {
            assert_eq!(both(text), (None, None), "{text}");
        }
    }

    #[test]
    fn a_node_differs_from_another_value() {
        let (node, _) = both(r#"{"a": [1, "x"], "b": true}"#);
        let node = node.unwrap();
        for other in [
            r#"{"a": [1, "x"]}"#,
            r#"{"a": [1, "y"], "b": true}"#,
            r#"{"a": [1], "b": true}"#,
            r#"{"a": [1, "x"], "c": true}"#,
            r#"{"a": [1.0, "x"], "b": true}"#,
            "null",
        ] {
            assert_ne!(node, both(other).1.unwrap(), "{other}");
        }
    }

    #[test]
    fn lookups_follow_the_ones_on_a_value() {
        let text = r#"{"a/b": {"m~n": [10, {"": "deep"}]}, "%41": 1, "A": 2, "c d": [3], "": 4}"#;
        let (node, value) = both(text);
        let (node, value) = (node.unwrap(), value.unwrap());
        let json = |found: Option<&SourceNode>| found.map(|n| serde_json::to_value(n).unwrap());
        for pointer in [
            "",
            "/",
            "/a~1b/m~0n/1/",
            "/a~1b/m~0n/0",
            "/a~1b/m~0n/00",
            "/a~1b/m~0n/+1",
            "/a~1b/m~0n/2",
            "/a~1b/m~0n/-",
            "/a/b",
            "/%41",
            "/c d/0",
            "/c%20d/0",
            "/A/x",
            "a",
        ] {
            assert_eq!(
                json(node.pointer(pointer)),
                value.pointer(pointer).cloned(),
                "{pointer}"
            );
            let reference = format!("#{pointer}");
            assert_eq!(
                json(node.lookup_component(&reference)),
                crate::utils::lookup_component(&value, &reference).cloned(),
                "{reference}"
            );
        }
        assert_eq!(node.lookup_component("other.json#/A"), None);
    }

    #[cfg(all(feature = "yaml", feature = "openapi"))]
    #[test]
    fn a_yaml_node_is_the_value_the_same_text_holds() {
        fn read<'a, T: Deserialize<'a>>(text: &'a str) -> Option<T> {
            serde_saphyr::from_str_with_options(text, crate::utils::yaml_options()).ok()
        }
        for text in [
            "a: 1\nb: [x, 'y', \"z\\n\", ~, true, 1.5, 0x10, .inf, 1e3]\n",
            "200: ok\ntrue: x\n1.5: y\n",
            "base: &b {k: v}\nuse: *b\nmerged:\n  <<: *b\n  l: w\n",
            "text: |\n  one\n  two\nfolded: >-\n  one\n  two\n",
            "big: 123456789012345678901234567890\nneg: -170141183460469231731687303715884105728\n",
            "date: 2024-01-02\nempty:\n",
            "a: 1\na: 2\n",
            "? [x]\n: y\n",
            "~: y\n",
            "a: [1\n",
        ] {
            let (node, value): (Option<SourceNode>, Option<Value>) = (read(text), read(text));
            assert_eq!(node.is_some(), value.is_some(), "{text}");
            if let (Some(node), Some(value)) = (node, value) {
                assert_eq!(node, value, "{text}");
            }
        }
    }
}
