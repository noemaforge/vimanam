//! Finds the references in anything serializable, without building its JSON.
//!
//! `--exclude-extension` has to read every schema and operation of a document,
//! typed and as written. Converting each to a [`serde_json::Value`] first cost
//! more than the comparison that follows, so [`References`] is filled by a
//! serializer that keeps only the strings that name something.

use std::collections::HashSet;

use serde::ser::{self, Serialize, Serializer};

/// What one or more values reference and declare, each as written.
#[derive(Debug, Default, PartialEq)]
pub(super) struct References {
    /// The values of `$ref` and `$dynamicRef`.
    pub(super) references: HashSet<String>,
    /// The values of a discriminator's `mapping` and `defaultMapping`, which
    /// are references or bare schema names.
    pub(super) mapped: HashSet<String>,
    /// The values of `$anchor` and `$dynamicAnchor`.
    pub(super) anchors: Vec<String>,
    /// The values of `$id`.
    pub(super) ids: Vec<String>,
    /// The values of the `$ref`s a scanned schema extends: its own and those of
    /// its `allOf` members, looking through inline members.
    pub(super) parents: Vec<String>,
    /// Whether a scanned schema, or one of those inline members, has a
    /// `discriminator`.
    pub(super) discriminated: bool,
}

impl References {
    /// Adds what `value` holds at any depth. Only [`Self::scan_schema`] sets
    /// `parents` and `discriminated`.
    pub(super) fn scan(&mut self, value: &impl Serialize) {
        self.scan_as(value, Role::NONE);
    }

    /// [`Self::scan`] for one schema object.
    pub(super) fn scan_schema(&mut self, schema: &impl Serialize) {
        self.scan_as(schema, Role::SCHEMA);
    }

    fn scan_as(&mut self, value: &impl Serialize, role: Role) {
        // Only a type that refuses to serialize itself can fail, and what it
        // held until then still counts.
        let _ = value.serialize(Scan {
            found: self,
            role,
            is_key: false,
        });
    }
}

/// What a value is to the object or list holding it. A value can have several
/// roles: a `mapping` entry named `$ref` is both a target and a reference.
#[derive(Clone, Copy, PartialEq)]
struct Role(u16);

impl Role {
    const NONE: Role = Role(0);
    /// A string that is a reference.
    const REFERENCE: Role = Role(1);
    /// A string in a `mapping`, or a `defaultMapping`.
    const TARGET: Role = Role(1 << 1);
    const ANCHOR: Role = Role(1 << 2);
    const ID: Role = Role(1 << 3);
    /// The `$ref` of a [`Role::SCHEMA`].
    const PARENT: Role = Role(1 << 4);
    /// A `discriminator` object.
    const DISCRIMINATOR: Role = Role(1 << 5);
    /// The `mapping` object of one.
    const MAPPING: Role = Role(1 << 6);
    /// The schema being scanned, or an `allOf` member of a [`Role::SCHEMA`].
    const SCHEMA: Role = Role(1 << 7);
    /// The `allOf` list of a [`Role::SCHEMA`].
    const ALL_OF: Role = Role(1 << 8);

    fn has(self, role: Role) -> bool {
        self.0 & role.0 != 0
    }

    fn and(self, role: Role, when: bool) -> Role {
        if when { Role(self.0 | role.0) } else { self }
    }

    /// The role of member `key` of an object that has this role.
    fn member(self, key: &str) -> Role {
        let role = Role::NONE.and(Role::TARGET, self.has(Role::MAPPING));
        match key {
            "$ref" => role
                .and(Role::REFERENCE, true)
                .and(Role::PARENT, self.has(Role::SCHEMA)),
            "$dynamicRef" => role.and(Role::REFERENCE, true),
            "$anchor" | "$dynamicAnchor" => role.and(Role::ANCHOR, true),
            "$id" => role.and(Role::ID, true),
            "discriminator" => role.and(Role::DISCRIMINATOR, true),
            "mapping" => role.and(Role::MAPPING, self.has(Role::DISCRIMINATOR)),
            "defaultMapping" => role.and(Role::TARGET, self.has(Role::DISCRIMINATOR)),
            "allOf" => role.and(Role::ALL_OF, self.has(Role::SCHEMA)),
            _ => role,
        }
    }

    /// The role of an item of a list that has this role.
    fn item(self) -> Role {
        Role::NONE.and(Role::SCHEMA, self.has(Role::ALL_OF))
    }
}

struct Scan<'a> {
    found: &'a mut References,
    /// The role of the value to come, or of the object it is a key of.
    role: Role,
    is_key: bool,
}

impl<'a> Scan<'a> {
    fn list(self) -> Members<'a> {
        Members {
            role: self.role,
            next: self.role.item(),
            found: self.found,
        }
    }

    fn object(self) -> Members<'a> {
        Members {
            role: self.role,
            next: Role::NONE,
            found: self.found,
        }
    }

    /// The content of an enum variant, which serde writes as `{variant: ...}`.
    fn variant(self, variant: &str) -> Scan<'a> {
        let role = self.found.member(self.role, variant);
        Scan { role, ..self }
    }
}

impl References {
    fn member(&mut self, object: Role, key: &str) -> Role {
        self.discriminated |= object.has(Role::SCHEMA) && key == "discriminator";
        object.member(key)
    }

    fn string(&mut self, role: Role, text: &str) {
        if role == Role::NONE {
            return;
        }
        if role.has(Role::REFERENCE) && !self.references.contains(text) {
            self.references.insert(text.to_owned());
        }
        if role.has(Role::TARGET) && !self.mapped.contains(text) {
            self.mapped.insert(text.to_owned());
        }
        for (wanted, strings) in [
            (Role::ANCHOR, &mut self.anchors),
            (Role::ID, &mut self.ids),
            (Role::PARENT, &mut self.parents),
        ] {
            if role.has(wanted) {
                strings.push(text.to_owned());
            }
        }
    }
}

/// The members of an object or the items of a list.
struct Members<'a> {
    found: &'a mut References,
    /// The role of the object or list.
    role: Role,
    /// The role of the next member or item.
    next: Role,
}

impl Members<'_> {
    fn value(&mut self, value: &(impl Serialize + ?Sized)) -> Result<(), Error> {
        value.serialize(Scan {
            found: self.found,
            role: self.next,
            is_key: false,
        })?;
        Ok(())
    }

    fn field(&mut self, key: &str, value: &(impl Serialize + ?Sized)) -> Result<(), Error> {
        self.next = self.found.member(self.role, key);
        self.value(value)
    }
}

type Error = serde_json::Error;

macro_rules! ignored {
    ($($method:ident: $type:ty),* $(,)?) => {
        $(fn $method(self, _: $type) -> Result<Role, Error> {
            Ok(Role::NONE)
        })*
    };
}

/// Serializing a key returns the role it gives its value; serializing anything
/// else returns nothing of interest.
impl<'a> Serializer for Scan<'a> {
    type Ok = Role;
    type Error = Error;
    type SerializeSeq = Members<'a>;
    type SerializeTuple = Members<'a>;
    type SerializeTupleStruct = Members<'a>;
    type SerializeTupleVariant = Members<'a>;
    type SerializeMap = Members<'a>;
    type SerializeStruct = Members<'a>;
    type SerializeStructVariant = Members<'a>;

    ignored! {
        serialize_bool: bool,
        serialize_i8: i8,
        serialize_i16: i16,
        serialize_i32: i32,
        serialize_i64: i64,
        serialize_i128: i128,
        serialize_u8: u8,
        serialize_u16: u16,
        serialize_u32: u32,
        serialize_u64: u64,
        serialize_u128: u128,
        serialize_f32: f32,
        serialize_f64: f64,
        serialize_bytes: &[u8],
        serialize_unit_struct: &'static str,
    }

    fn serialize_char(self, value: char) -> Result<Role, Error> {
        self.serialize_str(value.encode_utf8(&mut [0; 4]))
    }

    fn serialize_str(self, text: &str) -> Result<Role, Error> {
        if self.is_key {
            return Ok(self.found.member(self.role, text));
        }
        self.found.string(self.role, text);
        Ok(Role::NONE)
    }

    fn serialize_none(self) -> Result<Role, Error> {
        Ok(Role::NONE)
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Role, Error> {
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<Role, Error> {
        Ok(Role::NONE)
    }

    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> Result<Role, Error> {
        self.serialize_str(variant)
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> Result<Role, Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Role, Error> {
        value.serialize(self.variant(variant))
    }

    fn serialize_seq(self, _: Option<usize>) -> Result<Members<'a>, Error> {
        Ok(self.list())
    }

    fn serialize_tuple(self, _: usize) -> Result<Members<'a>, Error> {
        Ok(self.list())
    }

    fn serialize_tuple_struct(self, _: &'static str, _: usize) -> Result<Members<'a>, Error> {
        Ok(self.list())
    }

    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Members<'a>, Error> {
        Ok(self.variant(variant).list())
    }

    fn serialize_map(self, _: Option<usize>) -> Result<Members<'a>, Error> {
        Ok(self.object())
    }

    fn serialize_struct(self, name: &'static str, _: usize) -> Result<Members<'a>, Error> {
        // serde_json hands a number over as a struct holding its digits: a
        // numeric `mapping` is not an object, and its digits name nothing.
        let role = if name == "$serde_json::private::Number" {
            Role::NONE
        } else {
            self.role
        };
        Ok(Scan { role, ..self }.object())
    }

    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> Result<Members<'a>, Error> {
        Ok(self.variant(variant).object())
    }
}

impl ser::SerializeMap for Members<'_> {
    type Ok = Role;
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.next = key.serialize(Scan {
            found: self.found,
            role: self.role,
            is_key: true,
        })?;
        Ok(())
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.value(value)
    }

    fn end(self) -> Result<Role, Error> {
        Ok(Role::NONE)
    }
}

macro_rules! lists {
    ($($trait:ident::$method:ident),* $(,)?) => {
        $(impl ser::$trait for Members<'_> {
            type Ok = Role;
            type Error = Error;

            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
                self.value(value)
            }

            fn end(self) -> Result<Role, Error> {
                Ok(Role::NONE)
            }
        })*
    };
}

lists! {
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field,
}

macro_rules! structs {
    ($($trait:ident),* $(,)?) => {
        $(impl ser::$trait for Members<'_> {
            type Ok = Role;
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                self.field(key, value)
            }

            fn end(self) -> Result<Role, Error> {
                Ok(Role::NONE)
            }
        })*
    };
}

structs! { SerializeStruct, SerializeStructVariant }

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    /// What a scan must find in `value`, read off its JSON.
    fn expected(value: &Value, found: &mut References) {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        match value {
            Value::Object(map) => {
                let get = |key: &str| map.get(key).and_then(text);
                let references = ["$ref", "$dynamicRef"].map(get);
                found.references.extend(references.into_iter().flatten());
                let anchors = ["$anchor", "$dynamicAnchor"].map(get);
                found.anchors.extend(anchors.into_iter().flatten());
                found.ids.extend(get("$id"));
                if let Some(discriminator) = map.get("discriminator") {
                    let mapping = discriminator.get("mapping").and_then(Value::as_object);
                    let targets = mapping.into_iter().flat_map(|mapping| mapping.values());
                    let targets = targets.chain(discriminator.get("defaultMapping"));
                    found.mapped.extend(targets.filter_map(text));
                }
                map.values().for_each(|child| expected(child, found));
            }
            Value::Array(items) => items.iter().for_each(|item| expected(item, found)),
            _ => {}
        }
    }

    /// The same for what a schema extends.
    fn expected_parents(schema: &Value, found: &mut References) {
        found.discriminated |= schema.get("discriminator").is_some();
        let parent = schema.get("$ref").and_then(Value::as_str);
        found.parents.extend(parent.map(str::to_owned));
        let members = schema.get("allOf").and_then(Value::as_array);
        for member in members.into_iter().flatten() {
            expected_parents(member, found);
        }
    }

    fn sorted(mut found: References) -> References {
        found.anchors.sort();
        found.ids.sort();
        found.parents.sort();
        found
    }

    /// Checks both scans of `value` against its JSON; returns what they found.
    fn check(value: &impl Serialize, context: &str) -> References {
        let json = serde_json::to_value(value).unwrap();
        let mut wanted = References::default();
        expected(&json, &mut wanted);
        let mut found = References::default();
        found.scan(value);
        assert_eq!(sorted(found), sorted(wanted), "{context}");

        let mut wanted = References::default();
        expected(&json, &mut wanted);
        expected_parents(&json, &mut wanted);
        let mut found = References::default();
        found.scan_schema(value);
        let found = sorted(found);
        assert_eq!(found, sorted(wanted), "{context}");
        found
    }

    #[test]
    fn every_kind_of_reference_is_found() {
        let found = check(
            &json!({
                "$id": "urn:a",
                "$ref": "#/own",
                "allOf": [
                    {"$ref": "#/parent", "$anchor": "x"},
                    {"allOf": [{"$ref": "#/grandparent"}], "discriminator": null},
                    {"properties": {"p": {"$ref": "#/not-a-parent"}}},
                    [{"$ref": "#/in-a-list"}],
                ],
                "properties": {
                    "$ref": {"$dynamicRef": "#node", "$dynamicAnchor": "node"},
                    "mapping": {"type": "string"},
                    "allOf": {"allOf": [{"$ref": "#/not-a-parent-either"}]},
                },
                "discriminator": {
                    "propertyName": "kind",
                    "mapping": {"$ref": "Both", "a": "Bare", "b": "#/mapped", "c": {"d": "no"}},
                    "defaultMapping": "Default",
                    "$ref": "#/beside-mapping",
                },
                "mapping": {"a": "not a target"},
                "defaultMapping": "not a target",
                "enum": ["$ref", {"$ref": 5}, {"$ref": ["no"]}],
            }),
            "a schema",
        );
        assert_eq!(found.parents, ["#/grandparent", "#/own", "#/parent"]);
        assert!(found.discriminated);
        assert_eq!(
            found.mapped,
            ["#/mapped", "Bare", "Both", "Default"]
                .map(str::to_owned)
                .into()
        );
        assert_eq!(found.references.len(), 9, "{:?}", found.references);
    }

    #[test]
    fn a_number_names_nothing() {
        for number in [json!(5), json!(1.5), json!(u64::MAX)] {
            let found = check(
                &json!({"$ref": number, "discriminator": {"mapping": number}}),
                "a schema",
            );
            assert!(found.mapped.is_empty(), "{:?}", found.mapped);
            assert!(found.references.is_empty(), "{:?}", found.references);
        }
    }

    #[test]
    fn enums_and_structs_are_scanned_as_the_json_they_become() {
        #[derive(serde::Serialize)]
        #[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
        enum Kind {
            Discriminator {
                mapping: [(); 0],
                default_mapping: char,
            },
            #[serde(rename = "$ref")]
            Reference(&'static str),
            AllOf(Vec<Kind>),
            #[serde(rename = "mapping")]
            Pair(u8, Option<Box<Kind>>),
            Unit,
        }
        #[derive(serde::Serialize)]
        struct Holder {
            #[serde(rename = "$ref")]
            reference: Kind,
            #[serde(rename = "$id")]
            id: Option<&'static str>,
            #[serde(rename = "allOf")]
            all_of: (Kind, Kind),
        }
        let holder = Holder {
            reference: Kind::Unit,
            id: Some("i"),
            all_of: (
                Kind::Discriminator {
                    mapping: [],
                    default_mapping: 'd',
                },
                Kind::AllOf(vec![
                    Kind::Reference("#/a"),
                    Kind::Pair(1, Some(Box::new(Kind::Reference("#/b")))),
                ]),
            ),
        };
        let found = check(&holder, "a struct");
        assert_eq!(found.parents, ["#/a", "unit"]);
        assert!(found.discriminated && found.mapped.contains("d"));
    }

    /// Every fixture, whole and schema by schema, as JSON and as the typed
    /// model.
    #[cfg(feature = "openapi")]
    #[test]
    fn fixtures_are_scanned_as_the_json_they_become() {
        let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let (mut documents, mut references) = (0, 0);
        for entry in std::fs::read_dir(fixtures).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let context = path.display().to_string();
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            check(&value, &context);
            let node: crate::models::SourceNode = serde_json::from_str(&text).unwrap();
            assert_eq!(node, value, "{context}");
            check(&node, &context);
            let Ok(doc) = crate::parser::parse_openapi_bytes(text.as_bytes(), "json", None) else {
                continue;
            };
            documents += 1;
            for (name, schema) in &doc.schemas {
                let context = format!("{context}: {name}");
                references += check(schema, &context).references.len();
            }
            for endpoint in &doc.endpoints {
                let context = format!("{context}: {}", endpoint.path);
                references += check(&endpoint.parameters, &context).references.len();
                references += check(&endpoint.responses, &context).references.len();
                references += check(&endpoint.extensions, &context).references.len();
            }
        }
        assert!(
            documents > 30 && references > 50,
            "{documents} {references}"
        );
    }
}
