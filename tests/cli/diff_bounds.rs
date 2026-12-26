//! Bounds (#284): what a changed `minimum`, `maxLength`, `pattern` and their like
//! does to the values a schema accepts, wherever the keywords are written.
use crate::common::{vimanam, write_spec};
use crate::diff_unions::{Case, changes, check, fact, r, spec};
use serde_json::{Value, json};

/// Each pair, with every fact for a request and for a response.
fn rows(rows: &[(Value, Value, &[&str], &[&str])]) {
    within(rows, json!({}), json!({}));
}

fn within(rows: &[(Value, Value, &[&str], &[&str])], old: Value, new: Value) {
    let cases: Vec<Case> = rows
        .iter()
        .map(|(a, b, request, response)| Case {
            name: "bounds",
            old: a.clone(),
            new: b.clone(),
            components: (old.clone(), new.clone()),
            request,
            response,
        })
        .collect();
    check(&cases);
}

fn integer(bounds: Value) -> Value {
    typed("integer", bounds)
}

fn number(bounds: Value) -> Value {
    typed("number", bounds)
}

fn string(bounds: Value) -> Value {
    typed("string", bounds)
}

fn typed(name: &str, mut bounds: Value) -> Value {
    bounds["type"] = json!(name);
    bounds
}

#[test]
fn the_examples_of_284() {
    rows(&[
        (
            integer(json!({"minimum": 1, "maximum": 100})),
            integer(json!({"minimum": 1, "maximum": 50})),
            &["breaking /maximum changed"],
            &["non_breaking /maximum changed"],
        ),
        (
            string(json!({"maxLength": 10})),
            string(json!({"maxLength": 20})),
            &["non_breaking /maxLength changed"],
            &["review /maxLength changed"],
        ),
        (
            string(json!({})),
            string(json!({"pattern": "^a"})),
            &["breaking /pattern added"],
            &["non_breaking /pattern added"],
        ),
        (
            string(json!({"pattern": "^a"})),
            string(json!({"pattern": "^b"})),
            &["review /pattern changed"],
            &["review /pattern changed"],
        ),
        // One end tightened and the other loosened: each has its verdict.
        (
            integer(json!({"minimum": 1, "maximum": 5})),
            integer(json!({"minimum": 2, "maximum": 6})),
            &["non_breaking /maximum changed", "breaking /minimum changed"],
            &["review /maximum changed", "non_breaking /minimum changed"],
        ),
        (
            json!({"type": "array", "items": string(json!({"minLength": 2}))}),
            json!({"type": "array", "uniqueItems": true, "items": string(json!({"minLength": 1}))}),
            &[
                "non_breaking /items/minLength changed",
                "breaking /uniqueItems added",
            ],
            &[
                "review /items/minLength changed",
                "non_breaking /uniqueItems added",
            ],
        ),
    ]);
}

#[test]
fn the_same_limit_is_no_change() {
    for (old, new) in [
        // The two spellings of an exclusive limit.
        (
            number(json!({"minimum": 5, "exclusiveMinimum": true})),
            number(json!({"exclusiveMinimum": 5})),
        ),
        (
            number(json!({"maximum": 0.5, "exclusiveMaximum": true})),
            number(json!({"exclusiveMaximum": 0.5, "maximum": 7})),
        ),
        // The stricter one counts.
        (
            number(json!({"minimum": 5, "exclusiveMinimum": 2})),
            number(json!({"minimum": 5, "exclusiveMinimum": 4.5})),
        ),
        // The same integers.
        (
            integer(json!({"minimum": 1})),
            integer(json!({"exclusiveMinimum": 0})),
        ),
        (
            integer(json!({"maximum": 9.5})),
            integer(json!({"maximum": 9})),
        ),
        (integer(json!({"multipleOf": 0.5})), integer(json!({}))),
        (
            integer(json!({"multipleOf": 1.5})),
            integer(json!({"multipleOf": 3})),
        ),
        // Nothing is refused.
        (
            string(json!({"minLength": 0})),
            string(json!({"pattern": ".*"})),
        ),
        (
            json!({"type": "array", "minItems": 0, "uniqueItems": false}),
            json!({"type": "array"}),
        ),
        (
            json!({"type": "object"}),
            json!({"type": "object", "minProperties": 0}),
        ),
        (
            number(json!({"exclusiveMinimum": false})),
            number(json!({})),
        ),
        // Not without the inclusive limit.
        (number(json!({"exclusiveMinimum": true})), number(json!({}))),
        // The `format` of both sides says so already.
        (
            integer(json!({"format": "int32", "maximum": 2147483647})),
            integer(json!({"format": "int32", "minimum": -2147483648i64})),
        ),
        (
            integer(json!({"format": "int64", "maximum": i64::MAX})),
            integer(json!({"format": "int64"})),
        ),
        // A number is what it says.
        (
            number(json!({"minimum": 1})),
            number(json!({"minimum": 1.0})),
        ),
    ] {
        let none: &[&str] = &[];
        rows(&[
            (old.clone(), new.clone(), none, none),
            (new, old, none, none),
        ]);
    }
}

#[test]
fn the_whole_limit_decides() {
    rows(&[
        // The values alone do not say which way it went.
        (
            number(json!({"minimum": 5, "exclusiveMinimum": true})),
            number(json!({"exclusiveMinimum": 6})),
            &["breaking /exclusiveMinimum changed tightens_bound"],
            &["non_breaking /exclusiveMinimum changed tightens_bound"],
        ),
        (
            number(json!({"minimum": 5, "exclusiveMinimum": true})),
            number(json!({"exclusiveMinimum": 4})),
            &["non_breaking /minimum removed"],
            &["review /minimum removed"],
        ),
        (
            integer(json!({"multipleOf": 0.5})),
            integer(json!({"multipleOf": 0.4})),
            &["breaking /multipleOf changed tightens_bound"],
            &["non_breaking /multipleOf changed tightens_bound"],
        ),
        // `minimum` went down, and the limit up.
        (
            number(json!({"minimum": 5})),
            number(json!({"minimum": 1, "exclusiveMinimum": 6})),
            &["breaking /exclusiveMinimum added"],
            &["non_breaking /exclusiveMinimum added"],
        ),
        // 5 itself is no longer accepted.
        (
            number(json!({"minimum": 5})),
            number(json!({"minimum": 5, "exclusiveMinimum": true})),
            &["breaking /exclusiveMinimum added"],
            &["non_breaking /exclusiveMinimum added"],
        ),
        // A number between 0 and 1 is.
        (
            number(json!({"minimum": 1})),
            number(json!({"exclusiveMinimum": 0})),
            &["non_breaking /minimum removed"],
            &["review /minimum removed"],
        ),
        // Only one side had the format.
        (
            integer(json!({"format": "int32"})),
            integer(json!({"format": "int64", "maximum": 2147483647})),
            &["review /format changed", "breaking /maximum added"],
            &["review /format changed", "non_breaking /maximum added"],
        ),
    ]);
}

#[test]
fn numbers_are_compared_exactly() {
    rows(&[
        (
            number(json!({"multipleOf": 0.1})),
            number(json!({"multipleOf": 0.3})),
            &["breaking /multipleOf changed"],
            &["non_breaking /multipleOf changed"],
        ),
        (
            number(json!({"multipleOf": 0.3})),
            number(json!({"multipleOf": 0.1})),
            &["non_breaking /multipleOf changed"],
            &["review /multipleOf changed"],
        ),
        (
            number(json!({"multipleOf": 2})),
            number(json!({"multipleOf": 3})),
            &["breaking /multipleOf changed"],
            &["review /multipleOf changed"],
        ),
        // The same number as a float.
        (
            integer(json!({"minimum": 9007199254740992i64})),
            integer(json!({"minimum": 9007199254740993i64})),
            &["breaking /minimum changed"],
            &["non_breaking /minimum changed"],
        ),
        (
            integer(json!({"multipleOf": 3002399751580331i64})),
            integer(json!({"multipleOf": 9007199254740993i64})),
            &["breaking /multipleOf changed"],
            &["non_breaking /multipleOf changed"],
        ),
        // Too many digits for a float.
        (
            number(json!({"multipleOf": 0.1})),
            number(json!({"multipleOf": 1e30})),
            &["review /multipleOf changed"],
            &["review /multipleOf changed"],
        ),
    ]);
}

#[test]
fn a_bound_that_refuses_nothing_does_not_break() {
    rows(&[
        // No type that both versions accept is one it is about.
        (
            integer(json!({})),
            integer(json!({"minLength": 3})),
            &["review /minLength added refuses_nothing"],
            &["review /minLength added refuses_nothing"],
        ),
        // Without a type it is about strings.
        (
            json!({}),
            json!({"minLength": 3}),
            &["breaking /minLength added"],
            &["non_breaking /minLength added"],
        ),
        // Every value there was passes it.
        (
            json!({"enum": ["ab", "abc"]}),
            json!({"enum": ["ab", "abc"], "maxLength": 3, "minLength": 3}),
            &[
                "review /maxLength added refuses_nothing",
                "breaking /minLength added",
            ],
            &[
                "review /maxLength added refuses_nothing",
                "non_breaking /minLength added",
            ],
        ),
        (
            json!({"const": 6}),
            json!({"const": 6, "multipleOf": 3, "exclusiveMinimum": 6}),
            &[
                "breaking /exclusiveMinimum added",
                "review /multipleOf added refuses_nothing",
            ],
            &[
                "non_breaking /exclusiveMinimum added",
                "review /multipleOf added refuses_nothing",
            ],
        ),
    ]);
}

#[test]
fn a_reference_with_bounds_beside_it() {
    let low = || json!({"Low": number(json!({"minimum": 5}))});
    let with = |mut beside: Value| {
        beside["$ref"] = r("Low")["$ref"].clone();
        beside
    };
    within(
        &[
            // The limit is the target's and the modifier the sibling's.
            (
                r("Low"),
                with(json!({"exclusiveMinimum": true})),
                &["breaking /exclusiveMinimum added"],
                &["non_breaking /exclusiveMinimum added"],
            ),
            (
                with(json!({"minimum": 6})),
                with(json!({"minimum": 5, "exclusiveMinimum": 5})),
                &["non_breaking /minimum changed"],
                &["review /minimum changed"],
            ),
            (
                with(json!({"minimum": 6})),
                r("Low"),
                &["non_breaking /minimum changed"],
                &["review /minimum changed"],
            ),
            // One side has no reference.
            (
                r("Low"),
                number(json!({"minimum": 5, "maxLength": 3})),
                &["review /maxLength added refuses_nothing"],
                &["review /maxLength added refuses_nothing"],
            ),
            (
                number(json!({"exclusiveMinimum": 4})),
                r("Low"),
                &["breaking /minimum added"],
                &["non_breaking /minimum added"],
            ),
        ],
        low(),
        low(),
    );
}

/// Nobody knows what the target of a foreign reference says, so a bound that refuses
/// nothing may have replaced one that did.
#[test]
fn beside_a_reference_to_another_document() {
    let foreign = |mut beside: Value| {
        beside["$ref"] = json!("other.json#/X");
        beside
    };
    rows(&[(
        foreign(json!({})),
        foreign(json!({"minLength": 0, "exclusiveMinimum": false})),
        &["review /exclusiveMinimum added", "review /minLength added"],
        &["review /exclusiveMinimum added", "review /minLength added"],
    )]);
}

/// What a sibling replaces, the component was compared with. `minimum: 1.5` is
/// `minimum: 2` only for integers, and the limit of `int32` only for `int32`.
#[test]
fn a_component_seen_through_another_type() {
    let old = json!({
        "Whole": {"type": "integer", "minimum": 2},
        "Short": {"format": "int32", "type": "integer"},
        "Text": {"type": "integer"},
        "Listed": {"enum": ["abc"]},
    });
    let new = json!({
        "Whole": {"type": "integer", "minimum": 1.5},
        "Short": {"format": "int32", "type": "integer", "maximum": 2147483647},
        "Text": {"type": "integer", "maxLength": 3},
        "Listed": {"enum": ["abc"], "maxLength": 3},
    });
    for (name, beside, alone, through) in [
        ("Whole", json!({"type": "number"}), None, "non_breaking"),
        ("Short", json!({"format": "int64"}), None, "breaking"),
        (
            "Text",
            json!({"type": "string"}),
            Some("review"),
            "breaking",
        ),
        (
            "Listed",
            json!({"enum": ["abcd"]}),
            Some("review"),
            "breaking",
        ),
        (
            "Listed",
            json!({"const": "abcd"}),
            Some("review"),
            "breaking",
        ),
    ] {
        let mut overlay = beside.clone();
        overlay["$ref"] = r(name)["$ref"].clone();
        for (schema, expected) in [(r(name), alone), (overlay, Some(through))] {
            let found = changes(
                &spec(false, &schema, &old),
                &spec(false, &schema, &new),
                &[],
            );
            let severity = found
                .iter()
                .find(|change| change["native_kind"] == "component_schema_changed")
                .map(|change| change["severity"].as_str().unwrap());
            assert_eq!(severity, expected, "{schema}");
        }
    }
}

/// A component's own comparison holds for a use whose siblings leave alone what it
/// reads. The others see its keywords one by one.
#[test]
fn a_component_as_each_use_sees_it() {
    let old = json!({"C": {"minimum": 1, "maxLength": 9}});
    let new = json!({"C": {"exclusiveMinimum": 0, "maxLength": 8}});
    let with = |mut beside: Value| {
        beside["$ref"] = r("C")["$ref"].clone();
        beside
    };
    let same = |schema: Value| (schema.clone(), schema);
    for (beside, request, response) in [
        // 0.5 is accepted now.
        (
            json!({}),
            [
                "breaking component C /maxLength changed",
                "non_breaking component C /minimum removed",
            ],
            [
                "non_breaking component C /maxLength changed",
                "review component C /minimum removed",
            ],
        ),
        // Only `exclusiveMinimum: 0` is still the component's.
        (
            json!({"minimum": 3}),
            [
                "breaking component C /maxLength changed",
                "breaking component C /exclusiveMinimum added",
            ],
            [
                "non_breaking component C /maxLength changed",
                "non_breaking component C /exclusiveMinimum added",
            ],
        ),
    ] {
        let (a, b) = same(with(beside));
        for (is_response, expected) in [(false, request), (true, response)] {
            let found = changes(
                &spec(is_response, &a, &old),
                &spec(is_response, &b, &new),
                &[],
            );
            let found: Vec<String> = found
                .iter()
                .filter(|change| change["native_kind"] == "component_schema_changed")
                .map(fact)
                .collect();
            assert_eq!(found, expected, "{a}");
        }
    }
}

#[test]
fn in_a_union() {
    rows(&[
        // A string of four matches both members, and `oneOf` refuses it.
        (
            json!({"oneOf": [string(json!({"maxLength": 3})), string(json!({"minLength": 4}))]}),
            json!({"oneOf": [string(json!({"maxLength": 4})), string(json!({"minLength": 4}))]}),
            &["review /oneOf/0/maxLength changed may_overlap"],
            &["review /oneOf/0/maxLength changed may_overlap"],
        ),
        (
            json!({"oneOf": [string(json!({"maxLength": 4})), {"type": "boolean"}]}),
            json!({"oneOf": [string(json!({"maxLength": 3})), {"type": "boolean"}]}),
            &["breaking /oneOf/0/maxLength changed"],
            &["non_breaking /oneOf/0/maxLength changed"],
        ),
        // A union of one is its member.
        (
            integer(json!({"minimum": 1})),
            json!({"oneOf": [integer(json!({"exclusiveMinimum": 0}))]}),
            &[],
            &[],
        ),
        (
            integer(json!({"minimum": 1})),
            json!({"anyOf": [{"type": "null"}, integer(json!({"exclusiveMinimum": 1}))]}),
            &[
                "breaking /anyOf/1/exclusiveMinimum added",
                "non_breaking /anyOf/0 added",
            ],
            &[
                "non_breaking /anyOf/1/exclusiveMinimum added",
                "breaking /anyOf/0 added",
            ],
        ),
    ]);
}

#[test]
fn where_the_direction_is_not_known() {
    for (old, new, pointer) in [
        (
            json!({"not": {"minimum": 1}}),
            json!({"not": {"minimum": 2}}),
            "/not/minimum",
        ),
        (
            json!({"if": {"minimum": 1}}),
            json!({"if": {"minimum": 2}}),
            "/if/minimum",
        ),
        (
            json!({"default": {"minimum": 1}}),
            json!({"default": {"minimum": 2}}),
            "/default/minimum",
        ),
    ] {
        let row = format!("review {pointer} changed");
        rows(&[(old, new, &[&row], &[&row])]);
    }
    // A property that is called like a bound.
    rows(&[(
        json!({"properties": {"minimum": {"type": "string"}}}),
        json!({"properties": {"minimum": {"type": "integer"}}}),
        &["breaking /properties/minimum/type changed"],
        &["breaking /properties/minimum/type changed"],
    )]);
}

fn diff(old: &Value, new: &Value, args: &[&str]) -> (Option<i32>, Value) {
    let dir = tempfile::tempdir().unwrap();
    let old = write_spec(&dir, "old.json", old);
    let new = write_spec(&dir, "new.json", new);
    let output = vimanam()
        .args(["diff", &old, &new, "--format", "json", "--fail-on-breaking"])
        .args(args)
        .output()
        .unwrap();
    let document = serde_json::from_slice(&output.stdout).unwrap();
    (output.status.code(), document)
}

#[test]
fn a_stricter_request_fails_the_gate() {
    let loose = string(json!({"maxLength": 10}));
    let strict = string(json!({"maxLength": 5}));
    let none = json!({});
    for contract in ["1", "2"] {
        let code = |response: bool, old: &Value, new: &Value| {
            let (old, new) = (spec(response, old, &none), spec(response, new, &none));
            diff(&old, &new, &["--contract", contract]).0
        };
        assert_eq!(code(false, &loose, &strict), Some(3), "{contract}");
        assert_eq!(code(false, &strict, &loose), Some(0), "{contract}");
        assert_eq!(code(true, &loose, &strict), Some(0), "{contract}");
        assert_eq!(code(true, &strict, &loose), Some(0), "{contract}");
    }
}

#[test]
fn a_webhook_reverses_the_direction() {
    let hook = |schema: Value| {
        json!({
            "openapi": "3.1.0", "info": {"title": "t", "version": "1"},
            "webhooks": {"w": {"post": {
                "requestBody": {"content": {"application/json": {"schema": schema}}},
                "responses": {"200": {"description": "ok"}},
            }}},
        })
    };
    let loose = hook(string(json!({"maxLength": 10})));
    let strict = hook(string(json!({"maxLength": 5})));
    let severity = |old: &Value, new: &Value| {
        let (code, document) = diff(old, new, &[]);
        assert_eq!(code, Some(0));
        document["changes"][0]["severity"].clone()
    };
    assert_eq!(severity(&loose, &strict), "non_breaking");
    assert_eq!(severity(&strict, &loose), "review");
}

#[test]
fn every_kind_of_parameter() {
    let loose = json!({"type": "integer", "minimum": 1, "exclusiveMinimum": false});
    let strict = json!({"type": "integer", "exclusiveMinimum": 1});
    for location in ["query", "path", "header", "cookie"] {
        let doc = |schema: &Value| {
            json!({
                "openapi": "3.1.0", "info": {"title": "t", "version": "1"},
                "paths": {"/x/{p}": {"get": {
                    "parameters": [{"name": "p", "in": location, "required": true, "schema": schema}],
                    "responses": {"200": {"description": "ok"}},
                }}},
            })
        };
        parameter(&doc(&loose), &doc(&strict), location);
    }
    // Swagger 2.0 writes the keywords in the parameter.
    for location in ["query", "path", "header", "formData"] {
        let doc = |keywords: &Value| {
            let mut parameter = json!({"name": "p", "in": location, "required": true});
            for (key, value) in keywords.as_object().unwrap() {
                parameter[key] = value.clone();
            }
            json!({
                "swagger": "2.0", "info": {"title": "t", "version": "1"},
                "paths": {"/x/{p}": {"get": {
                    "parameters": [parameter],
                    "responses": {"200": {"description": "ok"}},
                }}},
            })
        };
        let loose = json!({"type": "integer", "minimum": 1});
        let strict = json!({"type": "integer", "minimum": 1, "exclusiveMinimum": true});
        parameter(&doc(&loose), &doc(&strict), location);
        let same = json!({"type": "integer", "minimum": 0, "exclusiveMinimum": true});
        let (code, document) = diff(&doc(&loose), &doc(&same), &[]);
        assert_eq!((code, &document["changes"]), (Some(0), &json!([])));
    }
}

/// The stricter parameter fails the gate with one fact, in either contract.
fn parameter(loose: &Value, strict: &Value, location: &str) {
    for contract in ["1", "2"] {
        for (old, new, code, severity) in [
            (loose, strict, 3, "breaking"),
            (strict, loose, 0, "non_breaking"),
        ] {
            let (found, document) = diff(old, new, &["--contract", contract]);
            let changes = document["changes"].as_array().unwrap();
            let severities: Vec<&Value> =
                changes.iter().map(|change| &change["severity"]).collect();
            assert_eq!(
                severities,
                [severity],
                "{location} {contract}: {changes:#?}"
            );
            assert_eq!(found, Some(code), "{location} {contract}");
        }
    }
}

/// The values of these records are the same, and their verdicts are not.
#[test]
fn what_decides_is_part_of_the_id() {
    let mut seen: Vec<(String, String)> = Vec::new();
    for (old, new) in [
        (integer(json!({})), integer(json!({"minLength": 3}))),
        (string(json!({})), string(json!({"minLength": 3}))),
        (
            number(json!({"minimum": 5, "exclusiveMinimum": true})),
            number(json!({"minimum": 0, "exclusiveMinimum": 4})),
        ),
        (
            number(json!({"minimum": 3, "exclusiveMinimum": true})),
            number(json!({"minimum": 3, "exclusiveMinimum": 4})),
        ),
        (
            json!({"exclusiveMinimum": true, "$ref": "other.json#/X"}),
            json!({"exclusiveMinimum": 4, "$ref": "other.json#/X"}),
        ),
    ] {
        let none = json!({});
        for change in changes(&spec(false, &old, &none), &spec(false, &new, &none), &[]) {
            let id = change["id"].as_str().unwrap().to_owned();
            let severity = change["severity"].as_str().unwrap().to_owned();
            for (other, rated) in &seen {
                assert!(*other != id || *rated == severity, "{change}");
            }
            seen.push((id, severity));
        }
    }
    let rated = |severity: &str| seen.iter().filter(|(_, rated)| rated == severity).count();
    assert_eq!((rated("breaking"), rated("review")), (2, 2), "{seen:?}");
}
