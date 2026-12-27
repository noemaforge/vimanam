//! Sets of types, and the members of `allOf`, `anyOf` and `oneOf`: which are
//! compared with each other, where a change is reported and how it is rated
//! (#281, #282, #283). Each case is run with the schema in a request body and in
//! a response, and lists every fact of the v2 JSON.
use crate::common::{vimanam, write_spec};
use serde_json::{Value, json};

pub(crate) struct Case<'a> {
    pub(crate) name: &'a str,
    pub(crate) old: Value,
    pub(crate) new: Value,
    /// `components.schemas` of the two documents.
    pub(crate) components: (Value, Value),
    pub(crate) request: &'a [&'a str],
    pub(crate) response: &'a [&'a str],
}

pub(crate) fn spec(response: bool, schema: &Value, components: &Value) -> Value {
    let content = json!({"application/json": {"schema": schema}});
    let operation = if response {
        json!({"responses": {"200": {"description": "ok", "content": content}}})
    } else {
        json!({
            "requestBody": {"required": true, "content": content},
            "responses": {"200": {"description": "ok"}},
        })
    };
    json!({
        "openapi": "3.1.0",
        "info": {"title": "t", "version": "1"},
        "paths": {"/x": {"post": operation}},
        "components": {"schemas": components},
    })
}

/// A reference to a component.
pub(crate) fn r(name: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{name}")})
}

/// `vimanam diff` as v2 JSON.
pub(crate) fn changes(old: &Value, new: &Value, args: &[&str]) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", old);
    let new = write_spec(&dir, "new.json", new);
    let output = vimanam()
        .timeout(std::time::Duration::from_secs(60))
        .args(["diff", &old, &new, "--format", "json"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let document: Value = serde_json::from_slice(&output.stdout).unwrap();
    document["changes"].as_array().unwrap().clone()
}

/// A change as `severity [component|type NAME] pointer operation [evidence]`.
pub(crate) fn fact(change: &Value) -> String {
    let text = |value: &Value| {
        let text = value.as_str().unwrap_or_else(|| panic!("{change}"));
        text.to_owned()
    };
    let details = &change["details"];
    let schema = details.get("schema_change").unwrap_or(details);
    let mut words = vec![text(&change["severity"])];
    match change["native_kind"].as_str().unwrap() {
        "component_schema_changed" => {
            words.extend(["component".to_owned(), text(&details["component"])]);
        }
        "surface_changed" => {
            let pointer = text(&change["native"]["pointer"]);
            words.extend([
                "type".to_owned(),
                pointer.split('/').nth(2).unwrap().to_owned(),
            ]);
        }
        _ => {}
    }
    words.push(text(&schema["pointer"]));
    let present = |side: &str| schema[side]["present"] == json!(true);
    words.push(
        match (present("before"), present("after")) {
            (true, true) => "changed",
            (true, false) => "removed",
            (false, true) => "added",
            (false, false) => panic!("{change}"),
        }
        .to_owned(),
    );
    for evidence in [
        "may_overlap",
        "null_on_both_sides",
        "declares_properties",
        "accepts_null",
        "feeds_unevaluated",
        "asserts_nothing",
        "refuses_nothing",
        "tightens_bound",
        "loosens_bound",
        "siblings_unclear",
    ] {
        // Written only when it holds.
        if let Some(value) = schema.get(evidence) {
            assert_eq!(value, &json!(true), "{change}");
            words.push(evidence.to_owned());
        }
    }
    words.join(" ")
}

pub(crate) fn check(cases: &[Case]) {
    let mut wrong = Vec::new();
    for case in cases {
        for (response, expected) in [(false, case.request), (true, case.response)] {
            let old = spec(response, &case.old, &case.components.0);
            let new = spec(response, &case.new, &case.components.1);
            let facts: Vec<String> = changes(&old, &new, &[]).iter().map(fact).collect();
            if facts != expected {
                let side = if response { "response" } else { "request" };
                wrong.push(format!("{} ({side}): {facts:#?}", case.name));
            }
            // The same document says nothing, whatever it holds.
            assert_eq!(
                changes(&new, &new, &[]),
                Vec::<Value>::new(),
                "{}",
                case.name
            );
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_examples_of_281() {
    check(&[
        Case {
            name: "p becomes optional",
            old: json!({"type": "object", "properties": {"p": {"type": "boolean"}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "boolean"}, {"type": "null"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["breaking /properties/p/anyOf/1 added"],
        },
        Case {
            name: "p is no longer optional",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "boolean"}, {"type": "null"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "boolean"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "a union of one",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}}),
            components: (json!({}), json!({})),
            request: &[],
            response: &[],
        },
        Case {
            name: "a schema wrapped in a union of one",
            old: json!({"type": "object", "properties": {"p": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            components: (json!({}), json!({})),
            request: &[],
            response: &[],
        },
        Case {
            name: "an object becomes one of two that may overlap",
            old: json!({"type": "object", "properties": {"p": {"type": "object"}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}]}}}),
            components: (json!({}), json!({})),
            request: &[
                "non_breaking /properties/p/oneOf/0/properties/a added",
                "breaking /properties/p/oneOf/0/required/a added may_overlap",
                "review /properties/p/oneOf/1 added may_overlap",
            ],
            response: &[
                "non_breaking /properties/p/oneOf/0/properties/a added",
                "review /properties/p/oneOf/0/required/a added may_overlap",
                "review /properties/p/oneOf/1 added may_overlap",
            ],
        },
        Case {
            name: "and back",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "object"}}}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /properties/p/properties/a removed",
                "breaking /properties/p/oneOf/1 removed may_overlap",
            ],
            response: &[
                "breaking /properties/p/properties/a removed",
                "review /properties/p/oneOf/1 removed may_overlap",
            ],
        },
    ]);
}

#[test]
fn the_examples_of_282() {
    check(&[
        Case {
            name: "wider",
            old: json!({"type": "object", "properties": {"p": {"type": "integer"}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "number"}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/type changed"],
            response: &["breaking /properties/p/type changed"],
        },
        Case {
            name: "narrower",
            old: json!({"type": "object", "properties": {"p": {"type": "number"}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "integer"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/type changed"],
            response: &["non_breaking /properties/p/type changed"],
        },
        Case {
            name: "neither",
            old: json!({"type": "object", "properties": {"p": {"type": "string"}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "integer"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/type changed"],
            response: &["breaking /properties/p/type changed"],
        },
        Case {
            name: "the format has its own rule",
            old: json!({"type": "object", "properties": {"p": {"type": "integer", "format": "int64"}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "number", "format": "float"}}}),
            components: (json!({}), json!({})),
            request: &[
                "review /properties/p/format changed",
                "non_breaking /properties/p/type changed",
            ],
            response: &[
                "review /properties/p/format changed",
                "breaking /properties/p/type changed",
            ],
        },
        Case {
            name: "null is a type",
            old: json!({"type": "object", "properties": {"p": {"type": "integer"}}}),
            new: json!({"type": "object", "properties": {"p": {"type": ["integer", "null"]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/nullable added"],
            response: &["breaking /properties/p/nullable added"],
        },
        Case {
            name: "same set",
            old: json!({"type": "object", "properties": {"p": {"type": ["integer", "number"]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "number"}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/type changed"],
            response: &["non_breaking /properties/p/type changed"],
        },
        Case {
            name: "the whole keyword",
            old: json!({"type": "object", "properties": {"p": {"minimum": 1}}}),
            new: json!({"type": "object", "properties": {"p": {"minimum": 1, "type": "integer"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/type added"],
            response: &["breaking /properties/p/type added"],
        },
        Case {
            name: "in a parameter-like list",
            old: json!({"type": "object", "properties": {"p": {"type": "array", "items": {"type": "integer"}}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "array", "items": {"type": "number"}}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/items/type changed"],
            response: &["breaking /properties/p/items/type changed"],
        },
    ]);
}

#[test]
fn the_examples_of_283() {
    check(&[
        Case {
            name: "inserted in the middle",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "removed from the middle",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "only reordered",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}, {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}]}}}),
            components: (json!({}), json!({})),
            request: &[],
            response: &[],
        },
        Case {
            name: "reordered allOf",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}, {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}]}}}),
            components: (json!({}), json!({})),
            request: &[],
            response: &[],
        },
        Case {
            name: "oneOf of different types",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"type": "boolean"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "integer"}, {"type": "string"}, {"type": "boolean"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/oneOf/0 added"],
            response: &["review /properties/p/oneOf/0 added"],
        },
        Case {
            name: "oneOf of overlapping types",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"type": "number"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "integer"}, {"type": "string"}, {"type": "number"}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/oneOf/0 added may_overlap"],
            response: &["review /properties/p/oneOf/0 added may_overlap"],
        },
        Case {
            name: "an overlapping member goes",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "integer"}, {"type": "string"}, {"type": "number"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"type": "number"}]}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/oneOf/0 removed may_overlap"],
            response: &["review /properties/p/oneOf/0 removed may_overlap"],
        },
        Case {
            name: "allOf gains a constraint",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"minProperties": 1}, {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/allOf/0 added"],
            response: &["non_breaking /properties/p/allOf/0 added"],
        },
        Case {
            name: "allOf loses a constraint",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"minProperties": 1}, {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/allOf/0 removed"],
            response: &["breaking /properties/p/allOf/0 removed"],
        },
        Case {
            name: "allOf gains a member that says nothing",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"description": "d"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/allOf/1 added"],
            response: &["non_breaking /properties/p/allOf/1 added"],
        },
        Case {
            name: "allOf gains an optional property",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/allOf/1 added declares_properties"],
            response: &["non_breaking /properties/p/allOf/1 added declares_properties"],
        },
        Case {
            name: "allOf loses a property",
            old: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}}]}}}),
            new: json!({"type": "object", "properties": {"p": {"allOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/allOf/1 removed declares_properties"],
            response: &["breaking /properties/p/allOf/1 removed declares_properties"],
        },
    ]);
}

#[test]
fn members_are_paired_before_they_are_compared() {
    check(&[
        Case {
            name: "in an allOf of an overlapping member",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"allOf": [{"enum": ["a"]}, {"minLength": 1}]}, {"minLength": 3}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"allOf": [{"enum": ["a", "b"]}, {"minLength": 1}]}, {"minLength": 3}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/oneOf/0/allOf/0/enum/b added may_overlap"],
            response: &["review /properties/p/oneOf/0/allOf/0/enum/b added may_overlap"],
        },
        Case {
            name: "in a union of an overlapping member",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"oneOf": [{"type": "string"}, {"type": "integer"}]}, {"minLength": 3}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"oneOf": [{"type": "string"}, {"type": "integer"}, {"type": "boolean"}]}, {"minLength": 3}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/oneOf/0/oneOf/2 added may_overlap"],
            response: &["review /properties/p/oneOf/0/oneOf/2 added may_overlap"],
        },
        Case {
            name: "by reference",
            old: json!({"anyOf": [{"$ref": "#/components/schemas/X", "nullable": true}, {"$ref": "#/components/schemas/Y"}]}),
            new: json!({"anyOf": [{"$ref": "#/components/schemas/Y"}, {"$ref": "#/components/schemas/X"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, "Y": {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, "Y": {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}}),
            ),
            request: &["breaking /anyOf/1/nullable removed"],
            response: &["non_breaking /anyOf/1/nullable removed"],
        },
        Case {
            name: "by constant",
            old: json!({"oneOf": [{"type": "object", "properties": {"kind": {"const": "a"}, "x": {"type": "string"}}, "required": ["kind", "x"]}, {"type": "object", "properties": {"kind": {"const": "b"}, "x": {"type": "string"}}, "required": ["kind", "x"]}]}),
            new: json!({"oneOf": [{"type": "object", "properties": {"kind": {"const": "b"}, "x": {"type": "string"}}, "required": ["kind", "x"]}, {"type": "object", "properties": {"kind": {"const": "a"}, "x": {"type": "integer"}}, "required": ["kind", "x"]}]}),
            components: (json!({}), json!({})),
            request: &["breaking /oneOf/1/properties/x/type changed"],
            response: &["breaking /oneOf/1/properties/x/type changed"],
        },
        Case {
            name: "by one-value enum",
            old: json!({"oneOf": [{"type": "object", "properties": {"k": {"enum": ["a"]}, "x": {"type": "string"}}, "required": ["k", "x"]}, {"type": "object", "properties": {"k": {"enum": ["b"]}, "x": {"type": "string"}}, "required": ["k", "x"]}]}),
            new: json!({"oneOf": [{"type": "object", "properties": {"k": {"enum": ["b"]}, "x": {"type": "string"}}, "required": ["k", "x"]}, {"type": "object", "properties": {"k": {"enum": ["a"]}, "x": {"type": "integer"}}, "required": ["k", "x"]}]}),
            components: (json!({}), json!({})),
            request: &["breaking /oneOf/1/properties/x/type changed"],
            response: &["breaking /oneOf/1/properties/x/type changed"],
        },
        Case {
            name: "by title",
            old: json!({"anyOf": [{"type": "object", "properties": {"x": {"type": "string"}}, "title": "A"}, {"type": "object", "properties": {"x": {"type": "boolean"}}, "title": "B"}]}),
            new: json!({"anyOf": [{"type": "object", "properties": {"x": {"type": "boolean"}}, "title": "B", "minProperties": 1}, {"type": "object", "properties": {"x": {"type": "integer"}}, "title": "A"}]}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /anyOf/0/minProperties added",
                "breaking /anyOf/1/properties/x/type changed",
            ],
            response: &[
                "non_breaking /anyOf/0/minProperties added",
                "breaking /anyOf/1/properties/x/type changed",
            ],
        },
        Case {
            name: "a title that two members have says nothing",
            old: json!({"anyOf": [{"type": "object", "properties": {"x": {"type": "string"}}, "title": "A"}, {"type": "object", "properties": {"y": {"type": "string"}}, "title": "A"}]}),
            new: json!({"anyOf": [{"type": "object", "properties": {"y": {"type": "integer"}}, "title": "A"}, {"type": "object", "properties": {"x": {"type": "integer"}}, "title": "B"}]}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /anyOf/0/properties/x removed",
                "non_breaking /anyOf/0/properties/y added",
                "breaking /anyOf/1/properties/y removed",
                "non_breaking /anyOf/1/properties/x added",
            ],
            response: &[
                "breaking /anyOf/0/properties/x removed",
                "non_breaking /anyOf/0/properties/y added",
                "breaking /anyOf/1/properties/y removed",
                "non_breaking /anyOf/1/properties/x added",
            ],
        },
        Case {
            name: "by position",
            old: json!({"anyOf": [{"type": "object", "properties": {"x": {"type": "string"}}}, {"type": "boolean"}]}),
            new: json!({"anyOf": [{"type": "boolean"}, {"type": "object", "properties": {"x": {"type": "integer"}}}]}),
            components: (json!({}), json!({})),
            request: &["breaking /anyOf/1/properties/x/type changed"],
            response: &["breaking /anyOf/1/properties/x/type changed"],
        },
        Case {
            name: "duplicates of anyOf say nothing",
            old: json!({"anyOf": [{"type": "string"}]}),
            new: json!({"anyOf": [{"type": "string"}, {"type": "string"}]}),
            components: (json!({}), json!({})),
            request: &[],
            response: &[],
        },
        Case {
            name: "duplicates of oneOf refuse everything",
            old: json!({"oneOf": [{"type": "string"}, {"type": "boolean"}]}),
            new: json!({"oneOf": [{"type": "string"}, {"type": "string"}, {"type": "boolean"}]}),
            components: (json!({}), json!({})),
            request: &["review /oneOf/1 added may_overlap"],
            response: &["review /oneOf/1 added may_overlap"],
        },
        Case {
            name: "null is never paired with something else",
            old: json!({"anyOf": [{"type": "string"}, {"type": "null"}]}),
            new: json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
            components: (json!({}), json!({})),
            request: &["breaking /anyOf/1 removed", "non_breaking /anyOf/1 added"],
            response: &["non_breaking /anyOf/1 removed", "review /anyOf/1 added"],
        },
        Case {
            name: "a nested union, reordered and edited",
            old: json!({"anyOf": [{"oneOf": [{"type": "string"}, {"type": "integer"}]}, {"type": "boolean"}]}),
            new: json!({"anyOf": [{"type": "boolean"}, {"oneOf": [{"type": "integer"}, {"type": "string"}, {"type": "object"}]}]}),
            components: (json!({}), json!({})),
            request: &["non_breaking /anyOf/1/oneOf/2 added"],
            response: &["review /anyOf/1/oneOf/2 added"],
        },
        Case {
            name: "members of a tuple keep their places",
            old: json!({"type": "array", "prefixItems": [{"type": "string"}, {"type": "integer"}]}),
            new: json!({"type": "array", "prefixItems": [{"type": "integer"}, {"type": "string"}]}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /prefixItems/0/type changed",
                "breaking /prefixItems/1/type changed",
            ],
            response: &[
                "breaking /prefixItems/0/type changed",
                "breaking /prefixItems/1/type changed",
            ],
        },
    ]);
}

#[test]
fn a_schema_is_compared_with_the_member_it_became() {
    check(&[
        Case {
            name: "null where two members may accept it",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"minLength": 1}], "nullable": true}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"minLength": 1}, {"type": "null"}]}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/oneOf/2 added may_overlap null_on_both_sides"],
            response: &["review /properties/p/oneOf/2 added may_overlap null_on_both_sides"],
        },
        Case {
            name: "null where two members may accept it, back",
            old: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"minLength": 1}, {"type": "null"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"oneOf": [{"type": "string"}, {"minLength": 1}], "nullable": true}}}),
            components: (json!({}), json!({})),
            request: &["review /properties/p/oneOf/2 removed may_overlap null_on_both_sides"],
            response: &["review /properties/p/oneOf/2 removed may_overlap null_on_both_sides"],
        },
        Case {
            name: "the format of the union and of its member",
            old: json!({"type": "object", "properties": {"p": {"format": "date", "anyOf": [{"type": "string", "format": "date"}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string"}}}),
            components: (json!({}), json!({})),
            request: &[
                "review /properties/p/format removed",
                "breaking /properties/p/anyOf/1 removed",
            ],
            response: &[
                "review /properties/p/format removed",
                "non_breaking /properties/p/anyOf/1 removed",
            ],
        },
        Case {
            name: "what the resolver found in the member",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"enum": [{"$ref": "#/components/schemas/X"}, 2]}, {"type": "string"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"enum": [{"const": 1}, 2]}}}),
            components: (json!({"X": {"const": 1}}), json!({"X": {"const": 1}})),
            request: &[
                "breaking /properties/p/anyOf/1 removed",
                "review /properties/p/enum/{\"$ref\":\"#~1components~1schemas~1X\"} changed",
            ],
            response: &[
                "non_breaking /properties/p/anyOf/1 removed",
                "review /properties/p/enum/{\"$ref\":\"#~1components~1schemas~1X\"} changed",
            ],
        },
        Case {
            name: "the format goes into the member",
            old: json!({"type": "object", "properties": {"p": {"type": "string", "format": "date"}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string", "format": "date"}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "the format goes into the member, back",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string", "format": "date"}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string", "format": "date"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "the format stays beside the union",
            old: json!({"type": "object", "properties": {"p": {"type": "string", "format": "date"}}}),
            new: json!({"type": "object", "properties": {"p": {"format": "date", "anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "the format stays beside the union, back",
            old: json!({"type": "object", "properties": {"p": {"format": "date", "anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string", "format": "date"}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "nullable goes into the member",
            old: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string", "nullable": true}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "nullable goes into the member, back",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string", "nullable": true}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "nullable in both places",
            old: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            new: json!({"type": "object", "properties": {"p": {"nullable": true, "anyOf": [{"type": "string", "nullable": true}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "nullable in both places, back",
            old: json!({"type": "object", "properties": {"p": {"nullable": true, "anyOf": [{"type": "string", "nullable": true}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "nullable stays beside the union",
            old: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            new: json!({"type": "object", "properties": {"p": {"nullable": true, "anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p/anyOf/1 added"],
            response: &["review /properties/p/anyOf/1 added"],
        },
        Case {
            name: "nullable stays beside the union, back",
            old: json!({"type": "object", "properties": {"p": {"nullable": true, "anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"type": "string", "nullable": true}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p/anyOf/1 removed"],
            response: &["non_breaking /properties/p/anyOf/1 removed"],
        },
        Case {
            name: "nothing was accepted",
            old: json!({"type": "object", "properties": {"p": {"not": {}}}}),
            new: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            components: (json!({}), json!({})),
            request: &["non_breaking /properties/p changed"],
            response: &["review /properties/p changed"],
        },
        Case {
            name: "nothing is accepted",
            old: json!({"type": "object", "properties": {"p": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}}),
            new: json!({"type": "object", "properties": {"p": {"not": {}}}}),
            components: (json!({}), json!({})),
            request: &["breaking /properties/p changed"],
            response: &["review /properties/p changed"],
        },
        Case {
            name: "a reference becomes optional",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"anyOf": [{"$ref": "#/components/schemas/X"}, {"type": "null"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &["non_breaking /anyOf/1 added"],
            response: &["breaking /anyOf/1 added"],
        },
        Case {
            name: "and its target is edited",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"anyOf": [{"$ref": "#/components/schemas/X"}, {"type": "null"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "integer"}}, "required": ["a"]}}),
            ),
            request: &[
                "non_breaking /anyOf/1 added",
                "breaking component X /properties/a/type changed",
                "breaking type X /properties/a/type changed",
            ],
            response: &[
                "breaking /anyOf/1 added",
                "breaking component X /properties/a/type changed",
                "breaking type X /properties/a/type changed",
            ],
        },
        Case {
            name: "a reference is no longer optional",
            old: json!({"anyOf": [{"$ref": "#/components/schemas/X"}, {"type": "null"}]}),
            new: json!({"$ref": "#/components/schemas/X"}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &["breaking /anyOf/1 removed"],
            response: &["non_breaking /anyOf/1 removed"],
        },
        Case {
            name: "nullable moves into a union",
            old: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            new: json!({"anyOf": [{"$ref": "#/components/schemas/X"}, {"type": "null"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &[],
            response: &[],
        },
        Case {
            name: "edited on the way",
            old: json!({"type": "string", "maxLength": 5}),
            new: json!({"anyOf": [{"type": "null"}, {"type": "string", "maxLength": 4}]}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /anyOf/1/maxLength changed",
                "non_breaking /anyOf/0 added",
            ],
            response: &[
                "non_breaking /anyOf/1/maxLength changed",
                "breaking /anyOf/0 added",
            ],
        },
        Case {
            name: "edited on the way back",
            old: json!({"anyOf": [{"type": "null"}, {"type": "string", "maxLength": 4}]}),
            new: json!({"type": "string", "maxLength": 5}),
            components: (json!({}), json!({})),
            request: &[
                "non_breaking /maxLength changed",
                "breaking /anyOf/0 removed",
            ],
            response: &["review /maxLength changed", "non_breaking /anyOf/0 removed"],
        },
        Case {
            name: "the member of the same type",
            old: json!({"type": "integer"}),
            new: json!({"anyOf": [{"type": "string"}, {"type": "integer"}, {"type": "boolean"}]}),
            components: (json!({}), json!({})),
            request: &["non_breaking /anyOf/0 added", "non_breaking /anyOf/2 added"],
            response: &["review /anyOf/0 added", "review /anyOf/2 added"],
        },
        Case {
            name: "no member of the same type",
            old: json!({"type": "boolean"}),
            new: json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
            components: (json!({}), json!({})),
            request: &[
                "breaking /anyOf/0/type changed",
                "non_breaking /anyOf/1 added",
            ],
            response: &["breaking /anyOf/0/type changed", "review /anyOf/1 added"],
        },
        Case {
            name: "a constraint beside the union stays",
            old: json!({"type": "string", "maxLength": 5}),
            new: json!({"maxLength": 5, "anyOf": [{"type": "string"}, {"type": "null"}]}),
            components: (json!({}), json!({})),
            request: &["breaking /type removed", "review /anyOf added"],
            response: &["breaking /type removed", "review /anyOf added"],
        },
        Case {
            name: "another union",
            old: json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
            new: json!({"oneOf": [{"type": "string"}, {"type": "integer"}]}),
            components: (json!({}), json!({})),
            request: &["review /anyOf removed", "review /oneOf added"],
            response: &["review /anyOf removed", "review /oneOf added"],
        },
        Case {
            name: "anything becomes a union",
            old: json!({}),
            new: json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
            components: (json!({}), json!({})),
            request: &["review /anyOf added"],
            response: &["review /anyOf added"],
        },
        Case {
            name: "an empty union",
            old: json!({"anyOf": []}),
            new: json!({"anyOf": [{"type": "string"}]}),
            components: (json!({}), json!({})),
            request: &["review /anyOf changed"],
            response: &["review /anyOf changed"],
        },
        Case {
            name: "a union without a member left",
            old: json!({"oneOf": [{"type": "string"}]}),
            new: json!({"oneOf": []}),
            components: (json!({}), json!({})),
            request: &["review /oneOf changed"],
            response: &["review /oneOf changed"],
        },
        Case {
            name: "true as a member",
            old: json!({"anyOf": [{"type": "string"}, true]}),
            new: json!({"anyOf": [{"type": "string"}]}),
            components: (json!({}), json!({})),
            request: &["breaking /anyOf/1 removed"],
            response: &["non_breaking /anyOf/1 removed"],
        },
        Case {
            name: "false as a member",
            old: json!({"anyOf": [{"type": "string"}, false]}),
            new: json!({"anyOf": [{"type": "string"}]}),
            components: (json!({}), json!({})),
            request: &["breaking /anyOf/1 removed"],
            response: &["non_breaking /anyOf/1 removed"],
        },
        Case {
            name: "true becomes a union",
            old: json!({"type": "array", "items": true}),
            new: json!({"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
            components: (json!({}), json!({})),
            request: &["review /items/anyOf added"],
            response: &["review /items/anyOf added"],
        },
        Case {
            name: "a discriminator",
            old: json!({"oneOf": [{"$ref": "#/components/schemas/X"}]}),
            new: json!({"oneOf": [{"$ref": "#/components/schemas/X"}], "discriminator": {"propertyName": "a"}}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &["review /discriminator added"],
            response: &["review /discriminator added"],
        },
        Case {
            name: "a new member under a discriminator",
            old: json!({"oneOf": [{"$ref": "#/components/schemas/X"}], "discriminator": {"propertyName": "kind"}}),
            new: json!({"oneOf": [{"$ref": "#/components/schemas/X"}, {"$ref": "#/components/schemas/Y"}], "discriminator": {"propertyName": "kind"}}),
            components: (
                json!({"X": {"type": "object", "properties": {"kind": {"const": "x"}}, "required": ["kind"]}, "Y": {"type": "object", "properties": {"kind": {"const": "y"}}, "required": ["kind"]}}),
                json!({"X": {"type": "object", "properties": {"kind": {"const": "x"}}, "required": ["kind"]}, "Y": {"type": "object", "properties": {"kind": {"const": "y"}}, "required": ["kind"]}}),
            ),
            request: &["non_breaking /oneOf/1 added"],
            response: &["review /oneOf/1 added"],
        },
        Case {
            name: "allOf of one",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"allOf": [{"$ref": "#/components/schemas/X"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &[],
            response: &[],
        },
    ]);
}

#[test]
fn components_follow_the_same_rules() {
    check(&[
        Case {
            name: "through a member behind a component",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/B"}}}, "B": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}, "X": {"enum": ["a"]}}),
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/B"}}}, "B": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}, "X": {"enum": ["a", "b"]}}),
            ),
            request: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
            response: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
        },
        Case {
            name: "through a member behind a component, beside an overlay",
            old: json!({"type": "object", "properties": {"m": {"$ref": "#/components/schemas/A"}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            new: json!({"type": "object", "properties": {"m": {"$ref": "#/components/schemas/A"}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            components: (
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/B"}}}, "B": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}, "X": {"enum": ["a"]}, "Z": {"type": "string"}}),
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/B"}}}, "B": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}, "X": {"enum": ["a", "b"]}, "Z": {"type": "string", "minLength": 1}}),
            ),
            request: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
            response: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
        },
        Case {
            name: "through a member before a component",
            old: json!({"oneOf": [{"$ref": "#/components/schemas/A"}, {"minLength": 1}]}),
            new: json!({"oneOf": [{"$ref": "#/components/schemas/A"}, {"minLength": 1}]}),
            components: (
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a"]}}),
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a", "b"]}}),
            ),
            request: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
            response: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
        },
        Case {
            name: "through a member before a component, beside an overlay",
            old: json!({"type": "object", "properties": {"m": {"oneOf": [{"$ref": "#/components/schemas/A"}, {"minLength": 1}]}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            new: json!({"type": "object", "properties": {"m": {"oneOf": [{"$ref": "#/components/schemas/A"}, {"minLength": 1}]}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            components: (
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a"]}, "Z": {"type": "string"}}),
                json!({"A": {"type": "object", "properties": {"b": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a", "b"]}, "Z": {"type": "string", "minLength": 1}}),
            ),
            request: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
            response: &[
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
        },
        Case {
            name: "through a member and beside it",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/B"}, "q": {"oneOf": [{"$ref": "#/components/schemas/B"}, {"minLength": 1}]}}}, "B": {"type": "object", "properties": {"x": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a"]}}),
                json!({"A": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/B"}, "q": {"oneOf": [{"$ref": "#/components/schemas/B"}, {"minLength": 1}]}}}, "B": {"type": "object", "properties": {"x": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a", "b"]}}),
            ),
            request: &[
                "non_breaking component X /enum/b added",
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
            response: &[
                "review component X /enum/b added",
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
            ],
        },
        Case {
            name: "through a member and beside it, beside an overlay",
            old: json!({"type": "object", "properties": {"m": {"$ref": "#/components/schemas/A"}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            new: json!({"type": "object", "properties": {"m": {"$ref": "#/components/schemas/A"}, "z": {"$ref": "#/components/schemas/Z", "minLength": 2}}}),
            components: (
                json!({"A": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/B"}, "q": {"oneOf": [{"$ref": "#/components/schemas/B"}, {"minLength": 1}]}}}, "B": {"type": "object", "properties": {"x": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a"]}, "Z": {"type": "string"}}),
                json!({"A": {"type": "object", "properties": {"p": {"$ref": "#/components/schemas/B"}, "q": {"oneOf": [{"$ref": "#/components/schemas/B"}, {"minLength": 1}]}}}, "B": {"type": "object", "properties": {"x": {"$ref": "#/components/schemas/X"}}}, "X": {"enum": ["a", "b"]}, "Z": {"type": "string", "minLength": 1}}),
            ),
            request: &[
                "non_breaking component X /enum/b added",
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
            response: &[
                "review component X /enum/b added",
                "review component X /enum/b added may_overlap",
                "review type X /enum/b added",
                "review type Z /minLength added",
            ],
        },
        Case {
            name: "a property of a member beside null, through an overlay",
            old: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            new: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            components: (
                json!({"X": {"nullable": true, "anyOf": [{"type": "string"}, {"type": "object", "properties": {"a": {"type": "string"}}}]}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "string"}}}, {"type": "null"}]}}),
            ),
            request: &[
                "non_breaking component X /anyOf/1/properties/b added",
                "non_breaking component X /anyOf/2 added",
                "non_breaking type X /anyOf/1/properties/b added",
            ],
            response: &[
                "non_breaking component X /anyOf/1/properties/b added",
                "breaking component X /anyOf/2 added",
                "non_breaking type X /anyOf/1/properties/b added",
            ],
        },
        Case {
            name: "another component that became a union, through an overlay",
            old: json!({"$ref": "#/components/schemas/A", "minLength": 2}),
            new: json!({"$ref": "#/components/schemas/B", "minLength": 2}),
            components: (
                json!({"A": {"type": "string"}, "B": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
                json!({"A": {"type": "string"}, "B": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
            ),
            request: &[
                "review component B /$ref changed",
                "breaking component B /type removed",
                "review component B /anyOf added",
            ],
            response: &[
                "review component B /$ref changed",
                "breaking component B /type removed",
                "review component B /anyOf added",
            ],
        },
        Case {
            name: "through not and a member",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"not": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}}, "X": {"enum": ["a"]}}),
                json!({"A": {"not": {"oneOf": [{"$ref": "#/components/schemas/X"}, {"minLength": 1}]}}, "X": {"enum": ["a", "b"]}}),
            ),
            request: &[
                "review component X /enum/b added",
                "review type X /enum/b added",
            ],
            response: &[
                "review component X /enum/b added",
                "review type X /enum/b added",
            ],
        },
        Case {
            name: "a member that may overlap",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"oneOf": [{"type": "string"}, {"minLength": 1}]}}),
                json!({"A": {"oneOf": [{"type": "string"}, {"minLength": 1}, {"type": "integer"}]}}),
            ),
            request: &[
                "review component A /oneOf/2 added may_overlap",
                "review type A /oneOf/2 added may_overlap",
            ],
            response: &[
                "review component A /oneOf/2 added may_overlap",
                "review type A /oneOf/2 added may_overlap",
            ],
        },
        Case {
            name: "allOf declares a property",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"allOf": [{"type": "string"}]}}),
                json!({"A": {"allOf": [{"type": "string"}, {"type": "object", "properties": {"a": {"type": "string"}}}]}}),
            ),
            request: &[
                "review component A /allOf/1 added declares_properties",
                "review type A /allOf/1 added declares_properties",
            ],
            response: &[
                "non_breaking component A /allOf/1 added declares_properties",
                "non_breaking type A /allOf/1 added declares_properties",
            ],
        },
        Case {
            name: "a boolean schema in the member that is left",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"type": "object", "properties": {"a": {"anyOf": [{"type": "object", "properties": {"b": true}}, {"type": "string"}]}}}}),
                json!({"A": {"type": "object", "properties": {"a": {"type": "object", "properties": {"b": false}}}}}),
            ),
            request: &[
                "breaking component A /properties/a/properties/b changed",
                "breaking component A /properties/a/anyOf/1 removed",
                "breaking type A /properties/a/properties/b changed",
                "breaking type A /properties/a/anyOf/1 removed",
            ],
            response: &[
                "review component A /properties/a/properties/b changed",
                "non_breaking component A /properties/a/anyOf/1 removed",
                "review type A /properties/a/properties/b changed",
                "non_breaking type A /properties/a/anyOf/1 removed",
            ],
        },
        Case {
            name: "a boolean schema in a member that moved",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"anyOf": [{"type": "object", "properties": {"b": true}}, {"type": "string"}]}}),
                json!({"A": {"anyOf": [{"type": "string"}, {"type": "object", "properties": {"b": false}}]}}),
            ),
            request: &[
                "breaking component A /anyOf/1/properties/b changed",
                "breaking type A /anyOf/1/properties/b changed",
            ],
            response: &[
                "review component A /anyOf/1/properties/b changed",
                "review type A /anyOf/1/properties/b changed",
            ],
        },
        Case {
            name: "an object like a boolean schema in another member",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"anyOf": [{"type": "object", "properties": {"b": true}}, {"type": "object", "properties": {"b": {}, "c": {"type": "string"}}}]}}),
                json!({"A": {"anyOf": [{"type": "object", "properties": {"b": false}}, {"type": "object", "properties": {"b": {"not": {}}, "c": {"type": "integer"}}}]}}),
            ),
            request: &[
                "breaking component A /anyOf/0/properties/b changed",
                "breaking component A /anyOf/1/properties/b changed",
                "breaking component A /anyOf/1/properties/c/type changed",
                "breaking type A /anyOf/0/properties/b changed",
                "breaking type A /anyOf/1/properties/b changed",
                "breaking type A /anyOf/1/properties/c/type changed",
            ],
            response: &[
                "review component A /anyOf/0/properties/b changed",
                "review component A /anyOf/1/properties/b changed",
                "breaking component A /anyOf/1/properties/c/type changed",
                "review type A /anyOf/0/properties/b changed",
                "review type A /anyOf/1/properties/b changed",
                "breaking type A /anyOf/1/properties/c/type changed",
            ],
        },
        Case {
            name: "only annotations and the order",
            old: json!({"$ref": "#/components/schemas/A"}),
            new: json!({"$ref": "#/components/schemas/A"}),
            components: (
                json!({"A": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
                json!({"A": {"anyOf": [{"type": "integer", "description": "x"}, {"type": "string", "description": "y"}]}}),
            ),
            request: &[],
            response: &[],
        },
        Case {
            name: "after a oneOf whose members overlap",
            old: json!({"type": "object", "properties": {"a": {"oneOf": [{"minLength": 1}, {"minLength": 2}]}, "b": {"$ref": "#/components/schemas/X"}}}),
            new: json!({"type": "object", "properties": {"a": {"oneOf": [{"minLength": 1}, {"minLength": 2}]}, "b": {"$ref": "#/components/schemas/X"}}}),
            components: (
                json!({"X": {"enum": ["a"]}}),
                json!({"X": {"enum": ["a", "b"]}}),
            ),
            request: &[
                "non_breaking component X /enum/b added",
                "non_breaking type X /enum/b added",
            ],
            response: &[
                "review component X /enum/b added",
                "review type X /enum/b added",
            ],
        },
        Case {
            name: "a member beside null, through an overlay",
            old: json!({"type": "object", "properties": {"p": {"$ref": "#/components/schemas/X", "nullable": true}}}),
            new: json!({"type": "object", "properties": {"p": {"$ref": "#/components/schemas/X", "nullable": true}}}),
            components: (
                json!({"X": {"nullable": true, "anyOf": [{"type": "string"}, {"type": "integer"}]}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "boolean"}, {"type": "null"}]}}),
            ),
            request: &[
                "breaking component X /anyOf/1/type changed",
                "non_breaking component X /anyOf/2 added",
                "breaking type X /anyOf/1/type changed",
            ],
            response: &[
                "breaking component X /anyOf/1/type changed",
                "breaking component X /anyOf/2 added",
                "breaking type X /anyOf/1/type changed",
            ],
        },
        Case {
            name: "a component becomes a union",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"$ref": "#/components/schemas/X"}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "null"}]}}),
            ),
            request: &[
                "non_breaking component X /anyOf/1 added",
                "non_breaking type X /anyOf/1 added",
            ],
            response: &[
                "breaking component X /anyOf/1 added",
                "breaking type X /anyOf/1 added",
            ],
        },
        Case {
            name: "a union becomes one of its members",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"$ref": "#/components/schemas/X"}),
            components: (
                json!({"X": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "null"}]}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
            ),
            request: &[
                "breaking component X /anyOf/1 removed",
                "breaking type X /anyOf/1 removed",
            ],
            response: &[
                "non_breaking component X /anyOf/1 removed",
                "non_breaking type X /anyOf/1 removed",
            ],
        },
        Case {
            name: "a member is inserted",
            old: json!({"$ref": "#/components/schemas/X"}),
            new: json!({"$ref": "#/components/schemas/X"}),
            components: (
                json!({"X": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}),
                json!({"X": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "object", "properties": {"b": {"type": "string"}}, "required": ["b"]}, {"type": "object", "properties": {"c": {"type": "string"}}, "required": ["c"]}]}}),
            ),
            request: &[
                "non_breaking component X /anyOf/1 added",
                "non_breaking type X /anyOf/1 added",
            ],
            response: &[
                "review component X /anyOf/1 added",
                "review type X /anyOf/1 added",
            ],
        },
        Case {
            name: "a use that constrains the union",
            old: json!({"$ref": "#/components/schemas/X", "minProperties": 1}),
            new: json!({"$ref": "#/components/schemas/X", "minProperties": 1}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}}),
                json!({"X": {"anyOf": [{"type": "object", "properties": {"a": {"type": "string"}}, "required": ["a"]}, {"type": "null"}]}}),
            ),
            request: &[
                "breaking component X /properties/a removed",
                "breaking component X /type removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
            response: &[
                "breaking component X /properties/a removed",
                "breaking component X /type removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
        },
        Case {
            name: "a use that is nullable itself",
            old: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            new: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            components: (
                json!({"X": {"oneOf": [{"type": "string"}, {"type": "null"}]}}),
                json!({"X": {"oneOf": [{"type": "string"}]}}),
            ),
            request: &[
                "breaking component X /oneOf/1 removed",
                "breaking type X /oneOf/1 removed",
            ],
            response: &[
                "non_breaking component X /oneOf/1 removed",
                "non_breaking type X /oneOf/1 removed",
            ],
        },
        Case {
            name: "behind an overlapping member",
            old: json!({"oneOf": [{"$ref": "#/components/schemas/X"}, {"$ref": "#/components/schemas/Y"}]}),
            new: json!({"oneOf": [{"$ref": "#/components/schemas/X"}, {"$ref": "#/components/schemas/Y"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "integer"}}}, "Y": {"type": "object", "properties": {"b": {"type": "string"}}}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "number"}}}, "Y": {"type": "object", "properties": {"b": {"type": "string"}}}}),
            ),
            request: &[
                "review component X /properties/a/type changed may_overlap",
                "review type X /properties/a/type changed",
            ],
            response: &[
                "breaking component X /properties/a/type changed may_overlap",
                "breaking type X /properties/a/type changed",
            ],
        },
        Case {
            name: "behind a member that overlaps nothing",
            old: json!({"oneOf": [{"$ref": "#/components/schemas/X"}, {"type": "string"}]}),
            new: json!({"oneOf": [{"$ref": "#/components/schemas/X"}, {"type": "string"}]}),
            components: (
                json!({"X": {"type": "object", "properties": {"a": {"type": "integer"}}}}),
                json!({"X": {"type": "object", "properties": {"a": {"type": "number"}}}}),
            ),
            request: &[
                "non_breaking component X /properties/a/type changed",
                "non_breaking type X /properties/a/type changed",
            ],
            response: &[
                "breaking component X /properties/a/type changed",
                "breaking type X /properties/a/type changed",
            ],
        },
        Case {
            name: "behind not",
            old: json!({"not": {"$ref": "#/components/schemas/X"}}),
            new: json!({"not": {"$ref": "#/components/schemas/X"}}),
            components: (
                json!({"X": {"anyOf": [{"type": "string"}]}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
            ),
            request: &[
                "review component X /anyOf/1 added",
                "review type X /anyOf/1 added",
            ],
            response: &[
                "review component X /anyOf/1 added",
                "review type X /anyOf/1 added",
            ],
        },
        Case {
            name: "a cycle through a union",
            old: json!({"$ref": "#/components/schemas/T"}),
            new: json!({"$ref": "#/components/schemas/T"}),
            components: (
                json!({"T": {"type": "object", "properties": {"next": {"anyOf": [{"$ref": "#/components/schemas/T"}, {"type": "null"}]}, "v": {"type": "string"}}}}),
                json!({"T": {"type": "object", "properties": {"next": {"anyOf": [{"type": "null"}, {"$ref": "#/components/schemas/T"}]}, "v": {"type": "integer"}}}}),
            ),
            request: &[
                "breaking component T /properties/v/type changed",
                "breaking type T /properties/v/type changed",
            ],
            response: &[
                "breaking component T /properties/v/type changed",
                "breaking type T /properties/v/type changed",
            ],
        },
        Case {
            name: "a cycle that becomes optional",
            old: json!({"$ref": "#/components/schemas/T"}),
            new: json!({"$ref": "#/components/schemas/T"}),
            components: (
                json!({"T": {"type": "object", "properties": {"next": {"$ref": "#/components/schemas/T"}}}}),
                json!({"T": {"type": "object", "properties": {"next": {"anyOf": [{"$ref": "#/components/schemas/T"}, {"type": "null"}]}}}}),
            ),
            request: &[
                "non_breaking component T /properties/next/anyOf/1 added",
                "non_breaking type T /properties/next/anyOf/1 added",
            ],
            response: &[
                "breaking component T /properties/next/anyOf/1 added",
                "breaking type T /properties/next/anyOf/1 added",
            ],
        },
        Case {
            name: "a union that holds itself",
            old: json!({"$ref": "#/components/schemas/T"}),
            new: json!({"$ref": "#/components/schemas/T"}),
            components: (
                json!({"T": {"anyOf": [{"$ref": "#/components/schemas/T"}, {"type": "string"}]}}),
                json!({"T": {"anyOf": [{"type": "string"}, {"$ref": "#/components/schemas/T"}, {"type": "integer"}]}}),
            ),
            request: &[
                "non_breaking component T /anyOf/2 added",
                "non_breaking type T /anyOf/2 added",
            ],
            response: &[
                "review component T /anyOf/2 added",
                "review type T /anyOf/2 added",
            ],
        },
    ]);
}

/// A component that became a union is compared as one member of it, and keyword by
/// keyword for a use with something beside its reference. Neither use sees the
/// changes that only the other comparison finds, also not those behind it.
#[test]
fn each_use_sees_the_comparison_its_overlay_leaves() {
    let plain = json!({"$ref": "#/components/schemas/X"});
    let overlaid = json!({"$ref": "#/components/schemas/X", "minLength": 2});
    let member = json!({"$ref": "#/components/schemas/Y"});
    let y = json!({"anyOf": [{"$ref": "#/components/schemas/Q"}, {"type": "integer"}]});
    let old = json!({"X": member, "Y": y, "Q": {"enum": ["a"]}});
    let new = json!({
        "X": {"anyOf": [member, {"type": "null"}]},
        "Y": y,
        "Q": {"enum": ["a", "b"]},
    });
    let seen = |request: &Value, response: &Value| -> Vec<String> {
        let spec = |components: &Value| {
            let mut document = spec(false, request, components);
            document["paths"]["/x"]["post"]["responses"]["200"]["content"] =
                json!({"application/json": {"schema": response}});
            document
        };
        changes(&spec(&old), &spec(&new), &[])
            .iter()
            .filter(|change| change["native_kind"] == "component_schema_changed")
            .map(|change| {
                let direction = change["details"]["direction"].as_str().unwrap();
                format!("{direction} {}", fact(change))
            })
            .collect()
    };
    assert_eq!(
        seen(&plain, &overlaid),
        [
            "request non_breaking component X /anyOf/1 added",
            "response breaking component X /anyOf/1 added",
            "response non_breaking component X /anyOf/1 removed",
            "response review component Y /$ref changed",
            "response review component Y /anyOf/0/enum/b added",
            "response review component Y /anyOf/1 added",
            "request non_breaking component Q /enum/b added",
        ]
    );
    // Without an overlay anywhere, nothing is seen of what only one shows.
    assert_eq!(
        seen(&plain, &plain),
        [
            "request non_breaking component X /anyOf/1 added",
            "response breaking component X /anyOf/1 added",
            "request non_breaking component Q /enum/b added",
            "response review component Q /enum/b added",
        ]
    );
    assert_eq!(
        seen(&overlaid, &plain),
        [
            "request non_breaking component X /anyOf/1 added",
            "response breaking component X /anyOf/1 added",
            "request breaking component X /anyOf/1 removed",
            "request review component Y /$ref changed",
            "request non_breaking component Y /anyOf/0/enum/b added",
            "request non_breaking component Y /anyOf/1 added",
            "response review component Q /enum/b added",
        ]
    );
}

#[test]
fn an_overlay_beside_a_reference_hides_only_what_it_replaces() {
    check(&[
        Case {
            name: "an annotation",
            old: json!({"$ref": "#/components/schemas/X", "description": "d"}),
            new: json!({"$ref": "#/components/schemas/X", "description": "d"}),
            components: (
                json!({"X": {"type": "string"}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
            ),
            request: &[
                "non_breaking component X /anyOf/1 added",
                "non_breaking type X /anyOf/1 added",
            ],
            response: &[
                "breaking component X /anyOf/1 added",
                "breaking type X /anyOf/1 added",
            ],
        },
        Case {
            name: "a constraint, over nullable written another way",
            old: json!({"$ref": "#/components/schemas/X", "minLength": 1}),
            new: json!({"$ref": "#/components/schemas/X", "minLength": 1}),
            components: (
                json!({"X": {"type": ["string", "null"]}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
            ),
            request: &[
                "breaking component X /type removed",
                "review component X /anyOf added",
            ],
            response: &[
                "breaking component X /type removed",
                "review component X /anyOf added",
            ],
        },
        Case {
            name: "nullable, over a member that changed",
            old: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            new: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            components: (
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "null"}]}}),
                json!({"X": {"anyOf": [{"type": "integer"}, {"type": "null"}]}}),
            ),
            request: &[
                "breaking component X /anyOf/0/type changed",
                "breaking type X /anyOf/0/type changed",
            ],
            response: &[
                "breaking component X /anyOf/0/type changed",
                "breaking type X /anyOf/0/type changed",
            ],
        },
        Case {
            name: "nullable, over a schema that became a union",
            old: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            new: json!({"$ref": "#/components/schemas/X", "nullable": true}),
            components: (
                json!({"X": {"type": "string"}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "integer"}, {"type": "null"}]}}),
            ),
            request: &[
                "breaking component X /type removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
                "review type X /anyOf/2 added",
            ],
            response: &[
                "breaking component X /type removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
                "review type X /anyOf/2 added",
            ],
        },
        Case {
            name: "a type, over a schema that became a union",
            old: json!({"$ref": "#/components/schemas/X", "type": "string"}),
            new: json!({"$ref": "#/components/schemas/X", "type": "string"}),
            components: (
                json!({"X": {"type": "string"}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
            ),
            request: &[
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
            response: &[
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
        },
        Case {
            name: "an enum, over a constant",
            old: json!({"$ref": "#/components/schemas/X", "enum": ["a"]}),
            new: json!({"$ref": "#/components/schemas/X", "enum": ["a"]}),
            components: (
                json!({"X": {"const": "a"}}),
                json!({"X": {"anyOf": [{"const": "a"}, {"const": "b"}]}}),
            ),
            request: &[
                "non_breaking component X /const removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
            response: &[
                "review component X /const removed",
                "review component X /anyOf added",
                "review type X /anyOf/1 added",
            ],
        },
        Case {
            name: "the union itself",
            old: json!({"anyOf": [{"$ref": "#/components/schemas/X", "anyOf": [{"type": "string"}]}]}),
            new: json!({"anyOf": [{"$ref": "#/components/schemas/X", "anyOf": [{"type": "string"}]}]}),
            components: (
                json!({"X": {"anyOf": [{"type": "string"}]}}),
                json!({"X": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
            ),
            request: &["review type X /anyOf/1 added"],
            response: &["review type X /anyOf/1 added"],
        },
    ]);
}

#[test]
fn changes_under_not_are_for_review() {
    check(&[
        Case {
            name: "a member added",
            old: json!({"not": {"anyOf": [{"type": "string"}]}}),
            new: json!({"not": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
            components: (json!({}), json!({})),
            request: &["review /not/anyOf/1 added"],
            response: &["review /not/anyOf/1 added"],
        },
        Case {
            name: "a schema becomes a union",
            old: json!({"not": {"type": "string"}}),
            new: json!({"not": {"anyOf": [{"type": "string"}, {"type": "integer"}]}}),
            components: (json!({}), json!({})),
            request: &["review /not/anyOf/1 added"],
            response: &["review /not/anyOf/1 added"],
        },
        Case {
            name: "a wider type",
            old: json!({"not": {"type": "integer"}}),
            new: json!({"not": {"type": "number"}}),
            components: (json!({}), json!({})),
            request: &["review /not/type changed"],
            response: &["review /not/type changed"],
        },
    ]);
}

/// One change ID stands for one verdict: whatever a verdict depends on is in the
/// change's details.
#[test]
fn one_change_id_has_one_verdict() {
    let string = || json!({"type": "string"});
    let integer = || json!({"type": "integer"});
    let null_type = || json!({"type": "null"});
    // The same edit beside members that overlap and members that do not, and with
    // and without another way to say `null`.
    let pairs = [
        (
            json!({"oneOf": [string()]}),
            json!({"oneOf": [string(), integer()]}),
        ),
        (
            json!({"oneOf": [string(), {"type": "number"}]}),
            json!({"oneOf": [string(), integer(), {"type": "number"}]}),
        ),
        (
            json!({"oneOf": [{"minLength": 1}]}),
            json!({"oneOf": [{"minLength": 1}, integer()]}),
        ),
        (
            json!({"anyOf": [string()]}),
            json!({"anyOf": [string(), null_type()]}),
        ),
        (
            json!({"anyOf": [string()], "nullable": true}),
            json!({"anyOf": [string(), null_type()], "nullable": true}),
        ),
        (
            json!({"anyOf": [string(), {}]}),
            json!({"anyOf": [string(), null_type(), {}]}),
        ),
        (
            json!({"allOf": [string()]}),
            json!({"allOf": [string(), {"minLength": 1}]}),
        ),
        (
            json!({"oneOf": [{"allOf": [string()]}, string()]}),
            json!({"oneOf": [{"allOf": [string(), {"minLength": 1}]}, string()]}),
        ),
    ];
    let mut cases: Vec<(Value, Value, Value)> = pairs
        .into_iter()
        .map(|(old, new)| (old, new, json!({})))
        .collect();
    // The same edit, where the difference is behind a reference or in a keyword
    // elsewhere.
    for target in [
        string(),
        null_type(),
        json!({}),
        json!({"items": string()}),
        json!({"properties": {"a": string()}}),
        json!({"properties": {"a": string()}, "required": ["a"]}),
    ] {
        for list in ["anyOf", "oneOf", "allOf"] {
            for beside in [
                json!({}),
                json!({"unevaluatedItems": false}),
                json!({"unevaluatedProperties": false}),
            ] {
                let mut short = beside;
                short[list] = json!([{"type": ["array", "object"]}]);
                let mut long = short.clone();
                long[list] = json!([{"type": ["array", "object"]}, r("T")]);
                cases.push((short, long, json!({"T": target})));
            }
        }
    }
    for response in [false, true] {
        let mut verdicts = std::collections::BTreeMap::new();
        for (a, b, components) in &cases {
            for (old, new) in [(a, b), (b, a)] {
                let old = spec(response, old, components);
                let new = spec(response, new, components);
                for change in changes(&old, &new, &[]) {
                    let id = change["id"].as_str().unwrap().to_owned();
                    let severity = change["severity"].clone();
                    let known = verdicts.entry(id).or_insert_with(|| severity.clone());
                    assert_eq!(known, &severity, "{change}");
                }
            }
        }
    }
}

/// `--contract 1` compares the same way; it only writes the result differently.
#[test]
fn contract_1_has_the_same_rules() {
    let none = json!({});
    let old = json!({"anyOf": [{"type": "string"}, {"type": "integer"}]});
    let new = json!({"anyOf": [{"type": "number"}, {"type": "string"}, {"type": "null"}]});
    for (response, expected) in [
        (
            false,
            [
                ("/anyOf/0/type", "non_breaking"),
                ("/anyOf/2", "non_breaking"),
            ],
        ),
        (
            true,
            [("/anyOf/0/type", "breaking"), ("/anyOf/2", "breaking")],
        ),
    ] {
        let (old, new) = (spec(response, &old, &none), spec(response, &new, &none));
        let found: Vec<(String, String)> = changes(&old, &new, &["--contract", "1"])
            .iter()
            .map(|change| {
                let schema = &change["details"]["schema_change"];
                let text = |value: &Value| value.as_str().unwrap().to_owned();
                (text(&schema["pointer"]), text(&change["severity"]))
            })
            .collect();
        let expected = expected.map(|(a, b)| (a.to_owned(), b.to_owned()));
        assert_eq!(found, expected);
    }
}

/// A parameter follows the rules of a request, and every output names a member by
/// its index in the new list, a removed one by its index in the old list.
#[test]
fn every_format_names_the_same_member() {
    let spec = |schema: Value| {
        json!({
            "openapi": "3.1.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/x": {"get": {
                "parameters": [{"name": "q", "in": "query", "schema": schema}],
                "responses": {"200": {"description": "ok"}},
            }}},
        })
    };
    let dir = tempfile::tempdir().unwrap();
    let old = spec(json!({"anyOf": [{"type": "boolean"}, {"type": "null"}, {"type": "string"}]}));
    let new = spec(json!({"anyOf": [{"type": "string", "minLength": 1}, {"type": "boolean"}]}));
    let (old, new) = (
        write_spec(&dir, "old.json", &old),
        write_spec(&dir, "new.json", &new),
    );
    for (format, removed, changed) in [
        ("markdown", "`/anyOf/1`", "`/anyOf/0/minLength`"),
        ("json", "\"/anyOf/1\"", "\"/anyOf/0/minLength\""),
        ("sarif", "/anyOf/1", "/anyOf/0/minLength"),
        ("github", "/anyOf/1", "/anyOf/0/minLength"),
        ("junit", "/anyOf/1", "/anyOf/0/minLength"),
    ] {
        let output = vimanam()
            .args(["diff", &old, &new, "--format", format, "--fail-on-breaking"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(3), "{format}");
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(removed), "{format}: {text}");
        assert!(text.contains(changed), "{format}: {text}");
        // The keys that pair the members stay inside.
        assert!(!text.contains("0000000"), "{format}: {text}");
        assert!(!text.contains("\\u0000"), "{format}: {text}");
    }
}

#[test]
fn every_format_says_what_a_severity_rests_on() {
    let dir = tempfile::tempdir().unwrap();
    let many = json!({"minLength": 1});
    let old = json!({"nullable": true, "oneOf": [{"type": "string"}, many]});
    let new = json!({"oneOf": [{"type": "string"}, many, {"type": "null"}]});
    let all = |member: &Value| json!({"allOf": [{"minProperties": 1}, member]});
    let extra = json!({"type": "object", "properties": {"a": {"type": "string"}}});
    let write = |name: &str, one: &Value, two: &Value| {
        let schema = json!({"type": "object", "properties": {"one": one, "two": two}});
        write_spec(&dir, name, &spec(false, &schema, &json!({})))
    };
    let old = write("old.json", &old, &json!({"allOf": [{"minProperties": 1}]}));
    let new = write("new.json", &new, &all(&extra));
    for format in ["markdown", "sarif", "github", "junit"] {
        let output = vimanam()
            .args(["diff", &old, &new, "--format", format])
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        for note in [
            "a value may match more than one member of the `oneOf`",
            "both versions accept `null` somewhere in this schema",
            "the member declares properties",
        ] {
            assert_eq!(text.matches(note).count(), 1, "{format}: {note}: {text}");
        }
    }
}

/// A boolean schema is reported as the document wrote it, also in a union member,
/// and only where it did.
#[test]
fn a_boolean_schema_in_a_member_is_reported_as_written() {
    let object = |b: Value, c: &str| json!({"type": "object", "properties": {"b": b, c: {}}});
    let never = json!({"not": {}});
    let text = json!({"type": "string"});
    let cases = [
        // The member that is left of a union, and one that moved.
        (
            json!({"anyOf": [object(json!(true), "c"), text]}),
            object(json!(false), "c"),
            vec![("/properties/b", json!(true), json!(false))],
        ),
        (
            object(json!(true), "c"),
            json!({"anyOf": [text, object(json!(false), "c")]}),
            vec![("/anyOf/1/properties/b", json!(true), json!(false))],
        ),
        (
            json!({"anyOf": [object(json!(true), "c"), object(json!({}), "d"), text]}),
            json!({"anyOf": [text, object(never.clone(), "c"), object(json!(false), "d")]}),
            vec![
                ("/anyOf/1/properties/b", json!(true), never.clone()),
                ("/anyOf/2/properties/b", json!({}), json!(false)),
            ],
        ),
    ];
    let reference = json!({"$ref": "#/components/schemas/A"});
    for (old, new, expected) in cases {
        let old = spec(false, &reference, &json!({"A": old}));
        let new = spec(false, &reference, &json!({"A": new}));
        for kind in ["component_schema_changed", "surface_changed"] {
            let mut found = Vec::new();
            for change in changes(&old, &new, &[]) {
                let details = change["details"].get("schema_change");
                let details = details.unwrap_or(&change["details"]);
                let pointer = details["pointer"].as_str().unwrap().to_owned();
                if change["native_kind"] == kind && pointer.ends_with("/b") {
                    let value = |side: &str| details[side]["value"].clone();
                    found.push((pointer, value("before"), value("after")));
                }
            }
            let expected: Vec<_> = expected
                .iter()
                .map(|(at, before, after)| ((*at).to_owned(), before.clone(), after.clone()))
                .collect();
            assert_eq!(found, expected, "{kind}");
        }
    }
}

#[test]
fn descriptions_are_compared_between_paired_members() {
    let described = |schema: Value, text: &str| {
        let mut schema = schema;
        schema["description"] = json!(text);
        schema
    };
    let text = |of: &str| described(json!({"type": "string"}), of);
    let number = |of: &str| described(json!({"type": "integer"}), of);
    let object =
        |of: &str, a: &str| described(json!({"type": "object", "properties": {"a": text(a)}}), of);
    let found = |old: Value, new: Value| -> Vec<String> {
        let (old, new) = (spec(false, &old, &json!({})), spec(false, &new, &json!({})));
        changes(&old, &new, &["--report-descriptions"])
            .iter()
            .filter(|change| change["kind"] == "description_changed")
            .map(|change| {
                let native = change["native"]["pointer"].as_str().unwrap();
                let value = |side: &str| change["details"][side]["value"].to_string();
                format!("{native} {} {}", value("before"), value("after"))
            })
            .collect()
    };
    assert_eq!(
        found(
            json!({"anyOf": [text("one"), number("two")]}),
            json!({"anyOf": [number("two"), text("uno")]}),
        ),
        ["/schema/anyOf/1/description \"one\" \"uno\""]
    );
    // The description of a union that stays one is its own.
    let union = json!({"anyOf": [text("one"), number("two")]});
    let turned = json!({"anyOf": [number("two"), text("one")]});
    assert_eq!(
        found(described(union, "x"), described(turned, "y")),
        ["/schema/description \"x\" \"y\""]
    );
    // A union that is reduced to one member has the description of the union, or
    // that of the member.
    for (old, expected) in [
        (json!({"anyOf": [object("one", "x"), number("two")]}), true),
        (
            described(json!({"anyOf": [object("two", "x"), number("two")]}), "one"),
            true,
        ),
        (json!({"anyOf": [object("two", "x"), number("two")]}), false),
    ] {
        let mut wanted = vec!["/properties/a/description \"x\" \"y\"".to_owned()];
        if !expected {
            wanted.push("/schema/description \"two\" \"one\"".to_owned());
        }
        assert_eq!(found(old, object("one", "y")), wanted);
    }
}

/// A member that accepts `null` lets it into a response, whichever way it says so
/// (review of #287).
#[test]
fn null_comes_in_through_any_member_that_accepts_it() {
    let string = || json!({"type": "string"});
    let null_type = || json!({"type": "null"});
    let components = || {
        json!({
            "Null": null_type(),
            "Nullable": {"type": "integer", "nullable": true},
            "Types": {"type": ["integer", "null"]},
            "Chain": r("Null"),
            "Union": {"anyOf": [{"type": "integer"}, r("Chain")]},
            "Integer": {"type": "integer"},
            "Loop": r("Loop"),
        })
    };
    let every = "accepts_null";
    let mut cases = Vec::new();
    for (name, member) in [
        ("a reference to null", r("Null")),
        ("a reference to a nullable schema", r("Nullable")),
        ("a reference to a set of types", r("Types")),
        ("a chain of references", r("Chain")),
        ("a reference to a union", r("Union")),
        ("const", json!({"const": null})),
        ("enum", json!({"enum": [null]})),
        (
            "a nested union",
            json!({"anyOf": [{"type": "integer"}, null_type()]}),
        ),
        (
            "a nested oneOf",
            json!({"oneOf": [{"type": "integer"}, r("Null")]}),
        ),
        ("no type", json!({})),
        ("a boolean schema", json!(true)),
        ("only about strings", json!({"minLength": 1})),
        ("every part of an allOf", json!({"allOf": [{}, r("Types")]})),
        ("not", json!({"not": {"type": "integer"}})),
        (
            "nullable: false beside a reference",
            json!({"$ref": "#/components/schemas/Null", "nullable": false}),
        ),
        // Not known, so not hidden.
        ("a reference that leads nowhere", r("Gone")),
        ("a loop", r("Loop")),
        (
            "a condition",
            json!({"if": {"type": "string"}, "then": {"type": "string"}}),
        ),
        (
            "a type beside a reference",
            json!({"$ref": "#/components/schemas/Null", "type": "string"}),
        ),
    ] {
        cases.push((name, member, true));
    }
    for (name, member) in [
        ("a reference to one type", r("Integer")),
        (
            "one part of an allOf",
            json!({"allOf": [r("Integer"), r("Null")]}),
        ),
        ("a value", json!({"const": 1})),
        (
            "a type and an enum with null",
            json!({"type": "integer", "enum": [1, null]}),
        ),
        ("nothing", json!(false)),
    ] {
        cases.push((name, member, false));
    }
    for (name, member, accepts) in cases {
        for (list, old) in [
            ("a schema becomes a union", string()),
            ("a union gains a member", json!({"anyOf": [string()]})),
        ] {
            let evidence = if accepts {
                format!(" {every}")
            } else {
                String::new()
            };
            let request = format!("non_breaking /anyOf/1 added{evidence}");
            let severity = if accepts { "breaking" } else { "review" };
            let response = format!("{severity} /anyOf/1 added{evidence}");
            check(&[Case {
                name: &format!("{name}: {list}"),
                old,
                new: json!({"anyOf": [string(), member]}),
                components: (components(), components()),
                request: &[&request],
                response: &[&response],
            }]);
        }
    }
}

/// `null` that was accepted before, or that the rest of the schema refuses, does
/// not come in.
#[test]
fn null_does_not_come_in_where_it_was_or_cannot_be() {
    let string = || json!({"type": "string"});
    let components = json!({
        "Null": {"type": "null"},
        "Nullable": {"type": "integer", "nullable": true},
    });
    let case = |name, old, new, request, response| Case {
        name,
        old,
        new,
        components: (components.clone(), components.clone()),
        request,
        response,
    };
    check(&[
        case(
            "the old schema accepts it through a reference",
            json!({"anyOf": [string(), r("Nullable")]}),
            json!({"anyOf": [string(), r("Nullable"), {"const": null}]}),
            &["non_breaking /anyOf/2 added null_on_both_sides accepts_null"],
            &["review /anyOf/2 added null_on_both_sides accepts_null"],
        ),
        case(
            "a written null beside a reference that accepts it",
            json!({"anyOf": [string(), r("Nullable")]}),
            json!({"anyOf": [string(), r("Nullable"), {"type": "null"}]}),
            &["non_breaking /anyOf/2 added null_on_both_sides"],
            &["review /anyOf/2 added null_on_both_sides"],
        ),
        case(
            "a type beside the union refuses it",
            json!({"type": "object", "anyOf": [{"required": ["a"]}]}),
            json!({"type": "object", "anyOf": [{"required": ["a"]}, {"required": ["b"]}]}),
            &["non_breaking /anyOf/1 added"],
            &["review /anyOf/1 added"],
        ),
        // `null` is the same member however it is written.
        case(
            "null moves behind a reference",
            json!({"anyOf": [string(), {"type": "null"}]}),
            json!({"anyOf": [r("Null"), string()]}),
            &[],
            &[],
        ),
        case(
            "null becomes part of another member",
            json!({"anyOf": [string(), {"type": "null"}]}),
            json!({"anyOf": [string(), r("Nullable")]}),
            &[
                "review /anyOf/1 removed null_on_both_sides",
                "non_breaking /anyOf/1 added null_on_both_sides accepts_null",
            ],
            &[
                "non_breaking /anyOf/1 removed null_on_both_sides",
                "review /anyOf/1 added null_on_both_sides accepts_null",
            ],
        ),
    ]);
}

/// `fail-on-breaking` reads the same verdict in OpenAPI 3.0, where a reference to a
/// nullable schema is the usual spelling.
#[test]
fn a_nullable_reference_fails_the_gate() {
    let side = |property: Value| {
        let schema = json!({"type": "object", "properties": {"p": property}});
        let components = json!({"N": {"type": "integer", "nullable": true}});
        let mut document = spec(true, &schema, &components);
        document["openapi"] = json!("3.0.3");
        document
    };
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", &side(json!({"type": "string"})));
    let new = write_spec(
        &dir,
        "new.json",
        &side(json!({"anyOf": [{"type": "string"}, r("N")]})),
    );
    vimanam()
        .args(["diff", &old, &new, "--fail-on-breaking"])
        .assert()
        .code(3);
}

/// What an `unevaluated*` keyword reads of an `allOf` member is lost with it (review
/// of #287).
#[test]
fn a_member_an_unevaluated_keyword_reads_is_for_review() {
    let named = |name: &str| json!({"properties": {name: {"type": "string"}}});
    let components = || json!({"List": {"prefixItems": [{"type": "string"}]}, "Named": named("b")});
    for (keyword, first, members) in [
        (
            "unevaluatedProperties",
            named("a"),
            vec![
                json!({"if": {"required": ["a"]}, "then": named("b")}),
                json!({"if": {"required": ["a"]}, "else": named("b")}),
                json!({"if": named("b")}),
                json!({"dependentSchemas": {"a": named("b")}}),
                json!({"dependentSchemas": {"a": r("Named")}}),
                json!({"unevaluatedProperties": {}}),
                // Not known.
                json!({"$dynamicRef": "#node"}),
                json!({"notAKeyword": 1}),
                r("Gone"),
            ],
        ),
        (
            "unevaluatedItems",
            json!({"prefixItems": [{"minLength": 1}]}),
            vec![
                json!({"prefixItems": [{}, {"type": "integer"}]}),
                json!({"items": {"type": "integer"}}),
                json!({"contains": {"type": "integer"}}),
                json!({"if": {"minItems": 2}, "then": r("List")}),
                r("List"),
                json!({"$dynamicRef": "#node"}),
            ],
        ),
    ] {
        for member in members {
            let short = json!({"allOf": [first]});
            let long = json!({"allOf": [first, member]});
            let closed = |schema: &Value| {
                let mut schema = schema.clone();
                schema[keyword] = json!(false);
                schema
            };
            // Beside the list, and in a schema that refers to the one with the list.
            let within = |schema: &Value| {
                let mut all = components();
                all["Inner"] = schema.clone();
                all
            };
            for (place, prefix, sides) in [
                (
                    "beside",
                    "",
                    [&short, &long].map(|schema| (closed(schema), components())),
                ),
                (
                    "above",
                    "component Inner ",
                    [&short, &long].map(|schema| (closed(&r("Inner")), within(schema))),
                ),
            ] {
                let [(short, few), (long, many)] = sides;
                for (response, old, new, expected) in [
                    (false, (&long, &many), (&short, &few), "removed"),
                    (true, (&short, &few), (&long, &many), "added"),
                ] {
                    let old = spec(response, old.0, old.1);
                    let new = spec(response, new.0, new.1);
                    // The facts about types say the same, and which others they name.
                    let facts: Vec<String> = changes(&old, &new, &[])
                        .iter()
                        .filter(|change| change["native_kind"] != "surface_changed")
                        .map(fact)
                        .collect();
                    let expected = format!("review {prefix}/allOf/1 {expected}");
                    assert!(
                        facts.iter().any(|fact| {
                            fact.starts_with(&expected) && fact.ends_with("feeds_unevaluated")
                        }),
                        "{keyword} {place} {member}: {facts:#?}"
                    );
                }
            }
        }
    }
}

/// Without such a keyword, or with a member that it reads nothing of, the member is
/// a constraint like any other.
#[test]
fn a_member_no_unevaluated_keyword_reads_is_a_constraint() {
    let object = json!({"type": "object"});
    let none = || (json!({}), json!({}));
    check(&[
        Case {
            name: "items, and no keyword",
            old: json!({"allOf": [object, {"items": {}}]}),
            new: json!({"allOf": [object]}),
            components: none(),
            request: &["non_breaking /allOf/1 removed"],
            response: &["breaking /allOf/1 removed"],
        },
        Case {
            name: "items, and the keyword for properties",
            old: json!({"allOf": [object], "unevaluatedProperties": false}),
            new: json!({"allOf": [object, {"items": {}}], "unevaluatedProperties": false}),
            components: none(),
            request: &["breaking /allOf/1 added"],
            response: &["non_breaking /allOf/1 added"],
        },
        Case {
            name: "only a constraint",
            old: json!({"allOf": [object, {"minProperties": 1}], "unevaluatedProperties": false}),
            new: json!({"allOf": [object], "unevaluatedProperties": false}),
            components: none(),
            request: &["non_breaking /allOf/1 removed"],
            response: &["breaking /allOf/1 removed"],
        },
    ]);
}

/// A member of `allOf` that refers to a schema that accepts everything is as good as
/// one that says so itself (review of #287).
#[test]
fn a_member_that_refers_to_everything_constrains_nothing() {
    let string = json!({"type": "string"});
    for everything in [
        json!(true),
        json!({}),
        json!({"description": "d"}),
        r("End"),
    ] {
        let components = json!({"Y": everything, "End": true});
        let (short, long) = (
            json!({"allOf": [string]}),
            json!({"allOf": [string, r("Y")]}),
        );
        check(&[
            Case {
                name: "added",
                old: short.clone(),
                new: long.clone(),
                components: (components.clone(), components.clone()),
                request: &["non_breaking /allOf/1 added asserts_nothing"],
                response: &["non_breaking /allOf/1 added asserts_nothing"],
            },
            Case {
                name: "removed",
                old: long,
                new: short,
                components: (components.clone(), components),
                request: &["non_breaking /allOf/1 removed asserts_nothing"],
                response: &["non_breaking /allOf/1 removed asserts_nothing"],
            },
        ]);
    }
}

/// `nullable: false` beside a reference forbids nothing in OpenAPI 3.0 or 3.1, so
/// what the target says about `null` is reported (review of #287).
#[test]
fn nullable_false_beside_a_reference_hides_nothing() {
    let using = |nullable: bool| json!({"$ref": "#/components/schemas/X", "nullable": nullable});
    let case = |name, nullable, old: Value, new: Value, request, response| Case {
        name,
        old: using(nullable),
        new: using(nullable),
        components: (json!({"X": old}), json!({"X": new})),
        request,
        response,
    };
    let of = |of: Value| json!({"type": of});
    let nullable = |of: &str| json!({"type": of, "nullable": true});
    check(&[
        case(
            "3.1, one type for null",
            false,
            of(json!(["boolean", "string"])),
            of(json!(["null", "boolean"])),
            &[
                "breaking component X /type changed",
                "non_breaking component X /nullable added",
                "breaking type X /type changed",
                "non_breaking type X /nullable added",
            ],
            &[
                "non_breaking component X /type changed",
                "breaking component X /nullable added",
                "non_breaking type X /type changed",
                "breaking type X /nullable added",
            ],
        ),
        case(
            "3.0, a narrower type and null",
            false,
            of(json!("number")),
            nullable("integer"),
            &[
                "breaking component X /type changed",
                "non_breaking component X /nullable added",
                "breaking type X /type changed",
                "non_breaking type X /nullable added",
            ],
            &[
                "non_breaking component X /type changed",
                "breaking component X /nullable added",
                "non_breaking type X /type changed",
                "breaking type X /nullable added",
            ],
        ),
        case(
            "the same type and null",
            false,
            of(json!("integer")),
            nullable("integer"),
            &[
                "non_breaking component X /nullable added",
                "non_breaking type X /nullable added",
            ],
            &[
                "breaking component X /nullable added",
                "breaking type X /nullable added",
            ],
        ),
        case(
            "nullable: true hides it",
            true,
            of(json!("integer")),
            nullable("integer"),
            &["review type X /nullable added"],
            &["review type X /nullable added"],
        ),
    ]);
}

/// The overlap of two members can make two changes one, which is reported once
/// (review of #287).
#[test]
fn a_change_is_reported_once() {
    let nullable = |schema: Value| json!({"oneOf": [schema], "nullable": true});
    let inner = [
        nullable(json!({"oneOf": [{"nullable": true}, {}]})),
        json!({"enum": ["b"]}),
    ];
    let outer = [
        json!({"oneOf": [inner[0]]}),
        json!({"oneOf": [inner[1], {}]}),
    ];
    // Once where it is used, and through a member that may overlap another one.
    let uses = [r("U"), json!({"oneOf": [r("U"), {}]})];
    let mut wrong = Vec::new();
    for (old, new) in [
        (&inner[0], &inner[1]),
        (&inner[1], &inner[0]),
        (&outer[0], &outer[1]),
        (&outer[1], &outer[0]),
    ] {
        for response in [false, true] {
            let inline = [old, new].map(|schema| spec(response, schema, &json!({})));
            let shared = [0, 1].map(|used| {
                [old, new].map(|schema| spec(response, &uses[used], &json!({"U": schema})))
            });
            // Both uses, each by an operation of its own.
            let mut both = shared[0].clone();
            for (side, other) in both.iter_mut().zip(&shared[1]) {
                side["paths"]["/y"] = other["paths"]["/x"].clone();
            }
            let [plain, overlapping] = shared;
            for (name, [old, new]) in [
                ("inline", inline),
                ("plain", plain),
                ("overlapping", overlapping),
                ("both", both),
            ] {
                let found = changes(&old, &new, &[]);
                assert!(!found.is_empty());
                let mut ids: Vec<&str> = found
                    .iter()
                    .map(|change| change["id"].as_str().unwrap())
                    .collect();
                ids.sort_unstable();
                if ids.windows(2).any(|pair| pair[0] == pair[1]) {
                    let facts: Vec<String> = found.iter().map(fact).collect();
                    wrong.push(format!("{name}, response: {response}: {facts:#?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `schema` without every `nullable: false` that is beside a `$ref`.
fn without_idle_nullable(schema: &Value) -> Value {
    match schema {
        Value::Object(map) => map
            .iter()
            .filter(|(key, value)| {
                !(map.contains_key("$ref") && *key == "nullable" && **value == json!(false))
            })
            .map(|(key, value)| (key.clone(), without_idle_nullable(value)))
            .collect(),
        Value::Array(items) => items.iter().map(without_idle_nullable).collect(),
        other => other.clone(),
    }
}

/// `nullable: false` beside a reference says nothing, wherever the reference is
/// and whatever it is compared with: every fact is the one of the same documents
/// without it (second review of #287). In data it is a key like any other
/// (`nullable_false_beside_a_reference_counts_in_data`).
#[test]
fn nullable_false_beside_a_reference_is_as_if_not_written() {
    let f = |name: &str| json!({"$ref": format!("#/components/schemas/{name}"), "nullable": false});
    let string = json!({"type": "string"});
    let boolean = json!({"type": "boolean"});
    let pairs = [
        ("bare", string.clone(), f("X")),
        ("two hops", string.clone(), f("Chain")),
        ("behind an alias", string.clone(), r("Alias")),
        ("at both hops", string.clone(), f("Alias")),
        ("in a component", string.clone(), r("All")),
        ("allOf", string.clone(), json!({"allOf": [f("X")]})),
        ("anyOf", string.clone(), json!({"anyOf": [f("X")]})),
        ("oneOf", string.clone(), json!({"oneOf": [f("X")]})),
        (
            "nested",
            string.clone(),
            json!({"allOf": [{"anyOf": [f("X")]}]}),
        ),
        ("another type", json!({"type": "number"}), f("Integer")),
        ("a type of the target", json!({"type": "boolean"}), f("X")),
        ("nothing about null", string.clone(), f("Text")),
        (
            "nullable there",
            json!({"type": "string", "nullable": true}),
            f("X"),
        ),
        (
            "other siblings",
            string.clone(),
            json!({"$ref": "#/components/schemas/X", "nullable": false, "minLength": 1}),
        ),
        (
            "one member of several",
            json!({"anyOf": [string, boolean]}),
            json!({"anyOf": [boolean, f("X")]}),
        ),
        (
            "a member that came",
            json!({"oneOf": [string]}),
            json!({"oneOf": [string, f("Null")]}),
        ),
        (
            "a member of allOf that came",
            json!({"allOf": [string]}),
            json!({"allOf": [string, f("Any")]}),
        ),
        (
            "a property",
            json!({"properties": {"p": string}}),
            json!({"properties": {"p": f("X")}}),
        ),
        (
            "items",
            json!({"items": string}),
            json!({"items": f("Chain")}),
        ),
        ("under not", json!({"not": string}), json!({"not": f("X")})),
        (
            "outside the grammar",
            json!({"if": string}),
            json!({"if": f("X")}),
        ),
        ("two references", f("Text"), f("X")),
        ("written on one side", f("X"), r("X")),
        (
            "written where null was allowed",
            json!({"$ref": "#/components/schemas/Text", "nullable": true}),
            f("Text"),
        ),
        (
            "written outside the grammar",
            json!({"if": f("Alias")}),
            json!({"if": r("X")}),
        ),
    ];
    for (version, x) in [
        ("3.0.3", json!({"type": "string", "nullable": true})),
        ("3.1.0", json!({"type": ["string", "null"]})),
    ] {
        let mut integer = x.clone();
        match &mut integer["type"] {
            Value::Array(types) => types[0] = json!("integer"),
            of => *of = json!("integer"),
        }
        // One side of every pair, in place and as a component, of a request and a
        // response.
        let document = |second: bool| {
            let mut document = spec(
                false,
                &json!({}),
                &json!({
                    "X": x, "Integer": integer, "Text": string,
                    "Any": {}, "Null": {"type": "null"},
                    "Chain": r("X"), "Alias": f("X"), "All": {"allOf": [f("X")]},
                }),
            );
            document["openapi"] = json!(version);
            for (name, a, b) in &pairs {
                let name = name.replace(' ', "-");
                let schema = if second { b } else { a };
                document["components"]["schemas"][&name] = schema.clone();
                for response in [false, true] {
                    for (place, schema) in [("inline", schema), ("component", &r(&name))] {
                        let side = if response { "response" } else { "request" };
                        document["paths"][format!("/{name}/{side}/{place}")] =
                            spec(response, schema, &json!({}))["paths"]["/x"].clone();
                    }
                }
            }
            document
        };
        let sides = [document(false), document(true)];
        let read = sides.each_ref().map(without_idle_nullable);
        for (old, new) in [(0, 1), (1, 0)] {
            let facts = |sides: &[Value; 2]| -> Vec<String> {
                let changes = changes(&sides[old], &sides[new], &[]);
                let of = |change: &Value| {
                    let of = match &change["details"]["structural"] {
                        Value::Null => fact(change),
                        what => format!("{} {what}", change["severity"]),
                    };
                    format!(
                        "{} {} {of}",
                        change["native"]["path"], change["native"]["pointer"]
                    )
                };
                changes.iter().map(of).collect()
            };
            let (found, expected) = (facts(&sides), facts(&read));
            let only = |these: &[String], those: &[String]| -> Vec<String> {
                let these = these.iter().filter(|fact| !those.contains(fact));
                these.cloned().collect()
            };
            assert!(
                found == expected && found.len() > pairs.len(),
                "{version} {old} -> {new}\nonly with it: {:#?}\nonly without it: {:#?}",
                only(&found, &expected),
                only(&expected, &found),
            );
        }
    }
}

/// The pairs that the second review of #287 found to pass the gate.
#[test]
fn nullable_false_beside_a_reference_does_not_pass_the_gate() {
    let x = |of: &str| json!({"X": {"type": of, "nullable": true}});
    let used = json!({"$ref": "#/components/schemas/X", "nullable": false});
    let string = json!({"type": "string"});
    for (response, old, new, components) in [
        (true, string.clone(), json!({"allOf": [used]}), x("string")),
        (true, string.clone(), json!({"anyOf": [used]}), x("string")),
        (false, json!({"allOf": [used]}), string.clone(), x("string")),
        (true, json!({"type": "number"}), used.clone(), x("integer")),
        // Nothing else differs.
        (true, string.clone(), used.clone(), x("string")),
        (false, used.clone(), string.clone(), x("string")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let [old, new] = [("old.json", &old), ("new.json", &new)].map(|(name, schema)| {
            let mut document = spec(response, schema, &components);
            document["openapi"] = json!("3.0.3");
            write_spec(&dir, name, &document)
        });
        vimanam()
            .args(["diff", &old, &new, "--fail-on-breaking"])
            .assert()
            .code(3);
    }
}

/// Data is no schema, whatever it looks like: in an `enum` member, a `const`, a
/// `default` and a keyword that is not known, `nullable: false` beside a reference
/// is a key like any other, as it was before (third review of #287). In a schema
/// around that data it is not.
#[test]
fn nullable_false_beside_a_reference_counts_in_data() {
    let x = json!({"type": "string", "nullable": true});
    let components = json!({"X": x, "Alias": used_as_not_null("X")});
    let [f, p] = [used_as_not_null("X"), r("X")];
    // What the first is replaced by the second reports in a request and in a
    // response, and what the second by the first does.
    const MEMBER: [&[&str]; 2] = [&["breaking", "non_breaking"], &["non_breaking", "review"]];
    const REVIEW: [&[&str]; 2] = [&["review"]; 2];
    const NOTHING: [&[&str]; 2] = [&[]; 2];
    for (name, old, new, expected) in [
        ("enum", json!({"enum": [f]}), json!({"enum": [p]}), MEMBER),
        (
            "enum, written out",
            json!({"enum": [x]}),
            json!({"enum": [f]}),
            MEMBER,
        ),
        ("const", json!({"const": f}), json!({"const": p}), REVIEW),
        (
            "const, written out",
            json!({"const": x}),
            json!({"const": f}),
            REVIEW,
        ),
        (
            "default",
            json!({"default": f}),
            json!({"default": p}),
            REVIEW,
        ),
        (
            "default, of an alias",
            json!({"default": r("Alias")}),
            json!({"default": p}),
            REVIEW,
        ),
        (
            "default, deep",
            json!({"default": [{"a": f}]}),
            json!({"default": [{"a": p}]}),
            REVIEW,
        ),
        (
            "examples",
            json!({"examples": [f]}),
            json!({"examples": [p]}),
            REVIEW,
        ),
        (
            "a keyword not known",
            json!({"foo": f}),
            json!({"foo": p}),
            REVIEW,
        ),
        (
            "data in if",
            json!({"if": {"const": f}}),
            json!({"if": {"const": p}}),
            REVIEW,
        ),
        (
            "the map of $defs",
            json!({"$defs": f}),
            json!({"$defs": p}),
            REVIEW,
        ),
        ("if", json!({"if": f}), json!({"if": p}), NOTHING),
        (
            "a schema in if",
            json!({"if": {"not": f}}),
            json!({"if": {"not": p}}),
            NOTHING,
        ),
        (
            "a list in if",
            json!({"if": {"allOf": [f]}}),
            json!({"if": {"allOf": [p]}}),
            NOTHING,
        ),
        (
            "$defs",
            json!({"$defs": {"a": f}}),
            json!({"$defs": {"a": p}}),
            NOTHING,
        ),
        (
            "dependentSchemas",
            json!({"dependentSchemas": {"a": f}}),
            json!({"dependentSchemas": {"a": p}}),
            NOTHING,
        ),
    ] {
        for (response, component, back) in [false, true].into_iter().flat_map(|a| {
            [false, true]
                .into_iter()
                .flat_map(move |b| [false, true].map(|c| (a, b, c)))
        }) {
            let document = |schema: &Value| {
                if component {
                    let mut components = components.clone();
                    components["T"] = schema.clone();
                    spec(response, &r("T"), &components)
                } else {
                    spec(response, schema, &components)
                }
            };
            let (old, new) = if back { (&new, &old) } else { (&old, &new) };
            let changes = changes(&document(old), &document(new), &[]);
            let mut found: Vec<&str> = changes
                .iter()
                .filter(|change| change["native_kind"] != json!("surface_changed"))
                .map(|change| change["severity"].as_str().unwrap())
                .collect();
            found.sort_unstable();
            assert_eq!(
                found,
                expected[usize::from(response)],
                "{name}, response: {response}, component: {component}, back: {back}: {changes:#?}"
            );
        }
    }
}

/// A reference to `name` with `nullable: false` beside it.
fn used_as_not_null(name: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{name}"), "nullable": false})
}

/// Whether a reference names nothing the document declares is not known to say
/// anything about `null`, so what is beside it counts, for the use, the component
/// and the named type alike (third review of #287).
#[test]
fn nullable_false_beside_a_reference_to_nothing_declared_counts() {
    for target in ["other.json#/X", "#/components/schemas/Gone"] {
        let bare = json!({"$ref": target});
        let idle = json!({"$ref": target, "nullable": false});
        for (old, new, operation) in [(&idle, &bare, "removed"), (&bare, &idle, "added")] {
            let facts = |old: &Value, new: &Value| -> Vec<String> {
                let document = |schema: &Value| spec(false, &r("T"), &json!({"T": schema}));
                let changes = changes(&document(old), &document(new), &[]);
                changes.iter().map(fact).collect()
            };
            assert_eq!(
                facts(old, new),
                [
                    format!("non_breaking component T /nullable {operation}"),
                    format!("non_breaking type T /nullable {operation}"),
                ],
            );
            // As a schema that became the one member of a union.
            assert_eq!(
                facts(&idle, &json!({"anyOf": [bare]})),
                [
                    "non_breaking component T /nullable removed",
                    "non_breaking type T /nullable removed",
                ],
            );
        }
    }
}

/// A keyword that `anyOf` members are not compared inside of is read the same way
/// when they are paired: `nullable: false` beside a reference tells no two members
/// apart in a schema, and does in data (third review of #287).
#[test]
fn nullable_false_beside_a_reference_pairs_members_as_it_is_read() {
    let components = json!({"X": {"type": "string", "nullable": true}});
    let union = |members: &[&Value]| json!({"anyOf": members});
    // Changed itself, so what is not equal to a member is paired by position.
    let [short, long] = [1, 2].map(|least| json!({"minLength": least}));
    for (keyword, value) in [
        ("else", (r("X"), used_as_not_null("X"))),
        (
            "then",
            (
                json!({"properties": {"a": r("X")}}),
                json!({"properties": {"a": used_as_not_null("X")}}),
            ),
        ),
        (
            "dependentSchemas",
            (
                json!({"a": {"allOf": [r("X")]}}),
                json!({"a": {"allOf": [used_as_not_null("X")]}}),
            ),
        ),
        ("default", (r("X"), used_as_not_null("X"))),
        (
            "else",
            (
                json!({"const": r("X")}),
                json!({"const": used_as_not_null("X")}),
            ),
        ),
    ] {
        let schema = !value.0.to_string().contains("const") && keyword != "default";
        let [bare, idle] = [&value.0, &value.1].map(|value| json!({ keyword: value }));
        for (old, new) in [(&bare, &idle), (&idle, &bare)] {
            let changes = changes(
                &spec(false, &union(&[old, &short]), &components),
                &spec(false, &union(&[&long, new]), &components),
                &[],
            );
            assert_eq!(changes.len() == 1, schema, "{old} to {new}: {changes:#?}");
        }
    }
}

/// The fact about a named type leaves `nullable: false` beside a reference out of
/// the lists and maps of schemas it shows, and the component's shows it as
/// written. They are one edit all the same (third review of #287).
#[test]
fn a_type_fact_is_linked_to_a_list_with_nullable_false_beside_a_reference() {
    let of = |schema: Value| json!({"X": {"type": "string", "nullable": true}, "T": schema});
    for (keyword, value) in [
        ("anyOf", json!([used_as_not_null("X"), {"type": "integer"}])),
        ("if", json!({"prefixItems": [used_as_not_null("X")]})),
        ("dependentSchemas", json!({"a": used_as_not_null("X")})),
        ("default", json!([used_as_not_null("X")])),
    ] {
        let mut with = json!({"minProperties": 1});
        let without = with.clone();
        with[keyword] = value;
        for (old, new) in [(&with, &without), (&without, &with)] {
            let mut changes = changes(
                &spec(false, &r("T"), &of(old.clone())),
                &spec(false, &r("T"), &of(new.clone())),
                &[],
            );
            // T also refers to one component more or less.
            changes.retain(|change| change["details"].get("structural").is_none());
            let [component, named] = &changes[..] else {
                panic!("{keyword}: {changes:#?}");
            };
            assert_eq!(component["native_kind"], "component_schema_changed");
            assert_eq!(named["native_kind"], "surface_changed");
            assert_eq!(named["same_edit_as"], json!([component["id"]]), "{keyword}");
        }
    }
}

/// `true` is `{}`: beside the reference it is compared with, `nullable: false` is
/// not reported either (third review of #287).
#[test]
fn nullable_false_beside_a_reference_is_not_compared_with_true() {
    let components = json!({"X": {"type": "string"}});
    for (old, new, operation) in [
        (json!(true), used_as_not_null("X"), "added"),
        (used_as_not_null("X"), json!(true), "removed"),
    ] {
        for response in [false, true] {
            let document = |schema: &Value| {
                let schema = json!({"properties": {"p": schema}});
                spec(response, &schema, &components)
            };
            let changes = changes(&document(&old), &document(&new), &[]);
            let found: Vec<String> = changes.iter().map(fact).collect();
            assert_eq!(found, [format!("review /properties/p/$ref {operation}")]);
        }
    }
}

/// A name that is no JSON Schema type is one more type, that no other one holds:
/// `file` in Swagger 2.
#[test]
fn an_unknown_type_is_compared_as_one_more() {
    let operation = |of: Value| {
        json!({
            "swagger": "2.0",
            "info": {"title": "t", "version": "1"},
            "paths": {"/x": {"post": {
                "consumes": ["multipart/form-data"],
                "parameters": [{"name": "f", "in": "formData", "type": of}],
                "responses": {"200": {"description": "ok", "schema": {"type": of}}},
            }}},
        })
    };
    let facts = |old: Value, new: Value| -> Vec<String> {
        let changes = changes(&operation(old), &operation(new), &[]);
        changes.iter().map(fact).collect()
    };
    for (old, new) in [("file", "string"), ("string", "file")] {
        assert_eq!(
            facts(json!(old), json!(new)),
            ["breaking /type changed"; 2],
            "{old} -> {new}"
        );
    }
    assert_eq!(facts(json!("file"), json!("file")), [""; 0]);
    // One more for a request, one more that is returned.
    let both = json!(["string", "file"]);
    assert_eq!(
        facts(json!("string"), both.clone()),
        ["breaking /type changed"; 2]
    );
}
