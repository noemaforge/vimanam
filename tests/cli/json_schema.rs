//! A JSON Schema draft-04 checker for the keywords the OASIS SARIF schema uses,
//! so SARIF output is checked against the published schema without a validator
//! dependency. A keyword it does not know fails the test instead of passing.

use serde_json::Value;

/// Every violation of `schema` in `value`, as `POINTER: message`.
pub(crate) fn violations(schema: &Value, value: &Value) -> Vec<String> {
    let mut found = Vec::new();
    check(schema, schema, value, "", &mut found);
    found
}

fn check(root: &Value, schema: &Value, value: &Value, at: &str, found: &mut Vec<String>) {
    let schema = schema.as_object().expect("a schema is an object");
    if let Some(target) = schema.get("$ref") {
        let pointer = target.as_str().unwrap().strip_prefix('#').unwrap();
        return check(root, root.pointer(pointer).unwrap(), value, at, found);
    }
    for (keyword, rule) in schema {
        let ok = match keyword.as_str() {
            "$schema" | "id" | "title" | "description" | "default" | "definitions" => true,
            "type" => match rule {
                Value::Array(names) => names.iter().any(|n| has_type(value, n.as_str().unwrap())),
                name => has_type(value, name.as_str().unwrap()),
            },
            "enum" => rule.as_array().unwrap().contains(value),
            "minimum" => value.as_f64().is_none_or(|n| n >= rule.as_f64().unwrap()),
            "maximum" => value.as_f64().is_none_or(|n| n <= rule.as_f64().unwrap()),
            "minItems" => value
                .as_array()
                .is_none_or(|a| a.len() as u64 >= rule.as_u64().unwrap()),
            "uniqueItems" => {
                let mut items = value.as_array().into_iter().flatten().enumerate();
                rule == &Value::Bool(false)
                    || items.all(|(at, item)| !value.as_array().unwrap()[..at].contains(item))
            }
            "format" => value
                .as_str()
                .is_none_or(|text| has_format(text, rule.as_str().unwrap())),
            "required" => value.as_object().is_none_or(|object| {
                let mut names = rule.as_array().unwrap().iter();
                names.all(|name| object.contains_key(name.as_str().unwrap()))
            }),
            "anyOf" | "oneOf" => {
                let branches = rule.as_array().unwrap().iter();
                let matching = branches
                    .filter(|branch| {
                        let mut errors = Vec::new();
                        check(root, branch, value, at, &mut errors);
                        errors.is_empty()
                    })
                    .count();
                matching == 1 || (keyword == "anyOf" && matching > 0)
            }
            "items" => {
                for (index, item) in value.as_array().into_iter().flatten().enumerate() {
                    check(root, rule, item, &format!("{at}/{index}"), found);
                }
                true
            }
            "properties" => {
                for (name, property) in rule.as_object().unwrap() {
                    if let Some(member) = value.get(name) {
                        check(root, property, member, &format!("{at}/{name}"), found);
                    }
                }
                true
            }
            "additionalProperties" => {
                let declared = schema.get("properties").and_then(Value::as_object);
                for (name, member) in value.as_object().into_iter().flatten() {
                    if declared.is_some_and(|names| names.contains_key(name)) {
                        continue;
                    }
                    match rule {
                        Value::Bool(true) => {}
                        Value::Bool(false) => found.push(format!("{at}: unexpected {name:?}")),
                        rule => check(root, rule, member, &format!("{at}/{name}"), found),
                    }
                }
                true
            }
            other => panic!("schema keyword {other:?} at {at:?} is not supported"),
        };
        if !ok {
            found.push(format!("{at}: violates {keyword} {rule}: {value}"));
        }
    }
}

fn has_type(value: &Value, name: &str) -> bool {
    match name {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        other => panic!("schema type {other:?} is not supported"),
    }
}

fn has_format(text: &str, name: &str) -> bool {
    match name {
        "uri" => is_uri_reference(text) && scheme(text).is_some(),
        "uri-reference" => is_uri_reference(text),
        other => panic!("schema format {other:?} is not supported"),
    }
}

/// RFC 3986 characters and percent-encoding, and no `:` in the first segment
/// of a relative reference.
pub(crate) fn is_uri_reference(text: &str) -> bool {
    let bytes = text.as_bytes();
    let characters = bytes.iter().enumerate().all(|(index, byte)| match byte {
        b'%' => bytes
            .get(index + 1..index + 3)
            .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)),
        _ => byte.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&'()*+,;=".contains(byte),
    });
    let first = text.split(['/', '?', '#']).next().unwrap_or("");
    characters && (scheme(text).is_some() || !first.contains(':'))
}

fn scheme(text: &str) -> Option<&str> {
    let (scheme, _) = text.split_once(':')?;
    let mut bytes = scheme.bytes();
    (bytes.next()?.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)))
    .then_some(scheme)
}

#[test]
fn the_checker_reports_violations() {
    use serde_json::json;
    let schema = json!({
        "type": "object",
        "required": ["uri"],
        "additionalProperties": false,
        "properties": {
            "uri": {"$ref": "#/definitions/uri"},
            "level": {"enum": ["note", "error"]},
            "line": {"type": "integer", "minimum": 1},
            "tags": {"type": "array", "uniqueItems": true, "minItems": 1,
                     "items": {"type": "string"}},
            "one": {"oneOf": [{"type": "string"}, {"enum": ["a", 1]}]},
        },
        "definitions": {"uri": {"type": "string", "format": "uri-reference"}},
    });
    let ok = json!({"uri": "a%20b/c", "level": "note", "line": 1, "tags": ["x"], "one": 1});
    assert_eq!(violations(&schema, &ok), Vec::<String>::new());
    for bad in [
        json!({}),
        json!({"uri": "a b"}),
        json!({"uri": "a:/ b"}),
        json!({"uri": "a%2"}),
        json!({"uri": "1:2/a"}),
        json!({"uri": "a", "extra": 1}),
        json!({"uri": "a", "level": "warn"}),
        json!({"uri": "a", "line": 0}),
        json!({"uri": "a", "tags": []}),
        json!({"uri": "a", "tags": ["x", "x"]}),
        json!({"uri": "a", "tags": [1]}),
        json!({"uri": "a", "one": "a"}),
    ] {
        assert_eq!(violations(&schema, &bad).len(), 1, "{bad}");
    }
}
