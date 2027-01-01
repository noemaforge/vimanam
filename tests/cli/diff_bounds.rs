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
    ]);
}

/// What the old `format` refused already is not refused by a limit that says so, and the
/// new `format` has a record of its own.
#[test]
fn the_limit_that_the_old_format_was() {
    rows(&[
        (
            integer(json!({"format": "int32"})),
            integer(json!({"format": "int64", "maximum": 2147483647})),
            &[
                "review /format changed",
                "review /maximum added refuses_nothing",
            ],
            &[
                "review /format changed",
                "review /maximum added refuses_nothing",
            ],
        ),
        (
            integer(json!({"format": "int32"})),
            integer(json!({"exclusiveMaximum": 2147483648i64, "minimum": -2147483648i64})),
            &[
                "review /format removed",
                "review /exclusiveMaximum added refuses_nothing",
                "review /minimum added refuses_nothing",
            ],
            &[
                "review /format removed",
                "review /exclusiveMaximum added refuses_nothing",
                "review /minimum added refuses_nothing",
            ],
        ),
        // The other way round nothing is lost, and nothing that a response gains is said
        // to be safe.
        (
            integer(json!({"format": "int64", "maximum": 2147483647})),
            integer(json!({"format": "int32"})),
            &["review /format changed", "non_breaking /maximum removed"],
            &["review /format changed", "review /maximum removed"],
        ),
        // One value less.
        (
            integer(json!({"format": "int32"})),
            integer(json!({"format": "int64", "maximum": 2147483646})),
            &["review /format changed", "breaking /maximum added"],
            &["review /format changed", "non_breaking /maximum added"],
        ),
        // The format that is new did not refuse anything yet.
        (
            integer(json!({"format": "int64"})),
            integer(json!({"format": "int32", "maximum": 2147483647})),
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
        // Neither a float nor 64 bits tell these apart.
        (
            serde_json::from_str(r#"{"type": "number", "maximum": 0.1234567890123456789}"#)
                .unwrap(),
            serde_json::from_str(r#"{"type": "number", "maximum": 0.1234567890123456788}"#)
                .unwrap(),
            &["breaking /maximum changed"],
            &["non_breaking /maximum changed"],
        ),
        (
            serde_json::from_str(r#"{"type": "integer", "maximum": 18446744073709551617}"#)
                .unwrap(),
            serde_json::from_str(r#"{"type": "integer", "maximum": 18446744073709551620}"#)
                .unwrap(),
            &["non_breaking /maximum changed"],
            &["review /maximum changed"],
        ),
        // Too many digits to be compared.
        (
            number(json!({"maximum": 1})),
            serde_json::from_str(
                r#"{"type": "number", "maximum": 1234567890123456789012345678901234567890}"#,
            )
            .unwrap(),
            &["review /maximum changed"],
            &["review /maximum changed"],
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

/// The severity and pointer of each change of a request, but for the facts about a type.
fn verdicts(version: &str, old: (&Value, &Value), new: (&Value, &Value)) -> Vec<String> {
    verdicts_of(false, version, old, new)
}

/// The same for a request or a response.
fn verdicts_of(
    response: bool,
    version: &str,
    old: (&Value, &Value),
    new: (&Value, &Value),
) -> Vec<String> {
    let [old, new] = [old, new].map(|(schema, components)| {
        let mut document = spec(response, schema, components);
        document["openapi"] = json!(version);
        document
    });
    let mut found: Vec<String> = changes(&old, &new, &[])
        .iter()
        .filter(|change| change["native_kind"] != "surface_changed")
        .map(fact)
        .collect();
    found.sort();
    found
}

/// The limit of a target and the one beside the `$ref` are both in force in OpenAPI 3.1.
/// In 3.0 the one beside it is ignored, and the worse verdict is shown.
#[test]
fn the_stricter_of_a_sibling_and_its_target() {
    let a = |mut beside: Value| {
        beside["$ref"] = r("A")["$ref"].clone();
        beside
    };
    let min = |minimum: i64| json!({"minimum": minimum});
    let none = &[][..];
    /// The two uses, `A` in the two documents, and what 3.0 and 3.1 report.
    type Case<'a> = (Value, Value, Value, Value, &'a [&'a str], &'a [&'a str]);
    #[rustfmt::skip]
    let cases: [Case; 19] = [
        // The sibling was loosened, and the limit is that of the target now.
        (a(min(10)), a(min(8)), min(5), min(20), &["breaking /minimum changed"], &["breaking /minimum changed"]),
        (a(min(10)), a(min(8)), min(5), min(9), &["breaking component A /minimum changed", "non_breaking /minimum changed"], &["non_breaking /minimum changed"]),
        // Only the target changed.
        (a(json!({"maximum": 100})), a(json!({"maximum": 100})), json!({}), json!({"maximum": 50}), &["breaking /maximum changed"], &["breaking /maximum changed"]),
        (a(min(10)), a(min(10)), min(5), min(7), &["breaking component A /minimum changed"], none),
        (a(min(10)), a(min(10)), min(20), min(5), &["non_breaking /minimum changed"], &["non_breaking /minimum changed"]),
        // The greatest integer stays 1 where both count.
        (a(json!({"exclusiveMaximum": 2})), a(json!({"exclusiveMaximum": 2})), integer(json!({})), integer(json!({"maximum": 1.5})), &["breaking component A /maximum added"], none),
        // A sibling that is laxer than the target says nothing.
        (a(min(3)), a(json!({})), min(5), min(5), none, none),
        (a(min(3)), a(min(4)), min(5), min(5), none, none),
        // The other keyword of the end.
        (a(min(3)), a(min(3)), min(1), json!({"exclusiveMinimum": 3}), &["breaking /exclusiveMinimum added"], &["breaking /exclusiveMinimum added"]),
        // Without a reference on the other side.
        (min(3), a(min(3)), json!({}), min(20), &["breaking /minimum changed"], &["breaking /minimum changed"]),
        (a(min(3)), min(3), min(20), json!({}), &["non_breaking /minimum changed"], &["non_breaking /minimum changed"]),
        (a(min(10)), min(8), min(5), json!({}), &["breaking /minimum changed siblings_unclear"], &["non_breaking /minimum changed"]),
        (min(10), a(min(10)), json!({}), min(5), &["non_breaking /minimum changed"], none),
        // Counts, flags, patterns and divisors.
        (a(json!({"minItems": 3})), a(json!({"minItems": 2})), json!({"minItems": 1}), json!({"minItems": 4}), &["breaking /minItems changed"], &["breaking /minItems changed"]),
        (a(json!({"uniqueItems": false})), a(json!({"uniqueItems": false})), json!({}), json!({"uniqueItems": true}), &["breaking /uniqueItems changed"], &["breaking /uniqueItems changed"]),
        (a(json!({"pattern": "a"})), a(json!({"pattern": "a"})), json!({}), json!({"pattern": "b"}), &["breaking component A /pattern added"], &["breaking component A /pattern added"]),
        (json!({"pattern": "a"}), a(json!({"pattern": "a"})), json!({}), json!({"pattern": "b"}), &["review /pattern changed"], &["review /pattern changed"]),
        (a(json!({"multipleOf": 6})), a(json!({"multipleOf": 3})), json!({}), json!({"multipleOf": 4}), &["breaking component A /multipleOf added", "non_breaking /multipleOf changed"], &["breaking component A /multipleOf added", "non_breaking /multipleOf changed"]),
        (json!({"multipleOf": 6}), a(json!({"multipleOf": 3})), json!({}), json!({"multipleOf": 4}), &["breaking /multipleOf changed"], &["breaking /multipleOf changed"]),
    ];
    for (old, new, target, changed, ignored, applied) in cases {
        let [target, changed] = [target, changed].map(|schema| json!({"A": schema}));
        for (version, expected) in [("3.0.3", ignored), ("3.1.0", applied)] {
            let found = verdicts(version, (&old, &target), (&new, &changed));
            assert_eq!(found, expected, "{version}: {old} -> {new}, {changed}");
        }
    }
}

/// `A` is a reference with a limit beside it too.
#[test]
fn the_strictest_of_a_chain() {
    let with = |name: &str, minimum: i64| {
        let mut schema = r(name);
        schema["minimum"] = json!(minimum);
        schema
    };
    let chain = |minimum: i64| json!({"A": with("B", 3), "B": {"minimum": minimum}});
    let mut found = Vec::new();
    for (version, minimum) in [("3.1.0", 20), ("3.1.0", 7), ("3.0.3", 7), ("3.0.3", 2)] {
        let used = with("A", 10);
        found.push(verdicts(
            version,
            (&used, &chain(1)),
            (&used, &chain(minimum)),
        ));
    }
    let of_a = "breaking component A /minimum changed";
    let of_b = "breaking component B /minimum changed";
    assert_eq!(found[0], ["breaking /minimum changed"]);
    assert_eq!(found[1], [""; 0]);
    assert_eq!(found[2], [of_a]);
    assert_eq!(found[3], [of_b]);
}

/// What a bound is read beside may be the target's.
#[test]
fn what_the_target_says_beside_a_bound() {
    let target = |schema: Value| (json!({"A": schema.clone()}), json!({"A": schema}));
    let a = |mut beside: Value| {
        beside["$ref"] = r("A")["$ref"].clone();
        beside
    };
    for (schema, old, new, expected) in [
        (
            integer(json!({"format": "int32"})),
            a(json!({})),
            a(json!({"maximum": 2147483647})),
            &[][..],
        ),
        (
            integer(json!({})),
            a(json!({"minimum": 1})),
            a(json!({"exclusiveMinimum": 0})),
            &[],
        ),
        (
            integer(json!({})),
            a(json!({})),
            a(json!({"maxLength": 3})),
            &["review /maxLength added refuses_nothing"],
        ),
        (
            json!({"enum": ["ab"]}),
            a(json!({})),
            a(json!({"maxLength": 2, "minLength": 3})),
            &[
                "breaking /minLength added",
                "review /maxLength added refuses_nothing",
            ],
        ),
        // 5 is refused: the target says that `minimum` is exclusive.
        (
            integer(json!({"minimum": 0, "exclusiveMinimum": true})),
            a(json!({"enum": [5, 6]})),
            a(json!({"enum": [5, 6], "minimum": 5})),
            &["breaking /minimum changed"],
        ),
    ] {
        let (before, after) = target(schema);
        let found = verdicts("3.0.3", (&old, &before), (&new, &after));
        assert_eq!(found, expected, "{old} -> {new}, {before}");
    }
}

/// `A` with `beside` beside it.
fn a(mut beside: Value) -> Value {
    beside["$ref"] = r("A")["$ref"].clone();
    beside
}

/// One pair of uses of `A`, which is the same in both documents, and what a request and
/// a response report.
struct Beside<'a> {
    name: &'a str,
    versions: &'a [&'a str],
    target: Value,
    old: Value,
    new: Value,
    request: &'a [&'a str],
    response: &'a [&'a str],
}

const BOTH: &[&str] = &["3.0.3", "3.1.0"];

fn check_beside(cases: &[Beside]) {
    for case in cases {
        let target = json!({"A": case.target});
        for version in case.versions {
            for (response, expected) in [(false, case.request), (true, case.response)] {
                let (old, new) = ((&case.old, &target), (&case.new, &target));
                let found = verdicts_of(response, version, old, new);
                assert_eq!(found, expected, "{}, {version}, {response}", case.name);
            }
        }
    }
}

/// Where a `type`, `format`, `enum` or `nullable` beside a `$ref` replaces another one of
/// its target, it is not certain what is in force, so no bound is Non-breaking.
#[test]
fn a_sibling_that_replaces_something_else_of_the_target() {
    let loosened = &["review /minimum changed siblings_unclear"][..];
    let clear = (
        &["non_breaking /minimum changed"][..],
        &["review /minimum changed"][..],
    );
    let of = |name, versions, target: Value, sibling: Value, (request, response)| {
        let mut old = sibling.clone();
        old["minimum"] = json!(3);
        let mut new = sibling;
        new["minimum"] = json!(2);
        Beside {
            name,
            versions,
            target,
            old,
            new: a(new),
            request,
            response,
        }
    };
    let unclear = (loosened, loosened);
    check_beside(&[
        of("type", BOTH, integer(json!({})), number(json!({})), unclear),
        of(
            "format",
            BOTH,
            integer(json!({"format": "int32"})),
            integer(json!({"format": "int64"})),
            unclear,
        ),
        of(
            "enum",
            BOTH,
            json!({"enum": [1, 2, 3]}),
            json!({"enum": [2, 3]}),
            unclear,
        ),
        of(
            "nullable: false",
            BOTH,
            integer(json!({"nullable": false})),
            integer(json!({"nullable": true})),
            unclear,
        ),
        // What the target says as well, in another order or not, and what it does not
        // write.
        of(
            "the same type",
            BOTH,
            integer(json!({})),
            integer(json!({})),
            clear,
        ),
        of(
            "the same enum",
            BOTH,
            json!({"enum": [3, 2]}),
            json!({"enum": [2, 3]}),
            clear,
        ),
        of("no type", BOTH, json!({}), integer(json!({})), clear),
        of(
            "no format",
            BOTH,
            integer(json!({})),
            integer(json!({"format": "int32"})),
            clear,
        ),
        // This is how OpenAPI 3.0 writes a nullable reference. In 3.1 the `type` of the
        // target still refuses `null`.
        of(
            "nullable: true",
            &["3.0.3"],
            integer(json!({})),
            integer(json!({"nullable": true})),
            clear,
        ),
        of(
            "nullable: true",
            &["3.1.0"],
            integer(json!({})),
            integer(json!({"nullable": true})),
            unclear,
        ),
    ]);
}

/// What is Breaking stays so, and a bound whose change `main` would show is not dropped.
#[test]
fn a_bound_beside_a_replaced_type() {
    let target = integer(json!({"minimum": 1}));
    check_beside(&[
        Beside {
            name: "tightened",
            versions: BOTH,
            target: target.clone(),
            old: number(json!({"minimum": 1})),
            new: a(number(json!({"minimum": 2}))),
            request: &["breaking /minimum changed siblings_unclear"],
            response: &["review /minimum changed siblings_unclear"],
        },
        // The target's `minimum: 1` is in force on both sides, but it is not what is
        // written.
        Beside {
            name: "dropped, laxer",
            versions: BOTH,
            target: target.clone(),
            old: number(json!({"minimum": 1})),
            new: a(number(json!({"minimum": 0}))),
            request: &["review /minimum changed siblings_unclear"],
            response: &["review /minimum changed siblings_unclear"],
        },
        Beside {
            name: "dropped, stricter",
            versions: BOTH,
            target: target.clone(),
            old: a(number(json!({"minimum": 0}))),
            new: number(json!({"minimum": 1})),
            request: &["review /minimum changed refuses_nothing"],
            response: &["review /minimum changed refuses_nothing"],
        },
        // With the `type` that the target has, nothing changed however it is read.
        Beside {
            name: "nothing replaced",
            versions: BOTH,
            target: target.clone(),
            old: integer(json!({"minimum": 1})),
            new: a(integer(json!({"minimum": 0}))),
            request: &[],
            response: &[],
        },
        Beside {
            name: "a sibling that is laxer than its target goes",
            versions: BOTH,
            target,
            old: a(json!({"minimum": 0})),
            new: a(json!({})),
            request: &[],
            response: &[],
        },
    ]);
}

/// Two references: where they say the same throughout, the same is in force.
#[test]
fn two_references_that_replace_a_type() {
    let target = |maximum: i64| json!({"A": integer(json!({"maximum": maximum}))});
    let of_a = "component A /maximum changed";
    let same = a(number(json!({})));
    let other = a(string(json!({})));
    for version in BOTH {
        let find = |response, old, new: &Value| {
            verdicts_of(response, version, (old, &target(5)), (new, &target(9)))
        };
        assert_eq!(find(false, &same, &same), [format!("non_breaking {of_a}")]);
        assert_eq!(find(true, &same, &same), [format!("review {of_a}")]);
        // A stricter target stays Breaking.
        let found = verdicts(version, (&same, &target(9)), (&other, &target(5)));
        let breaking = format!("breaking {of_a} siblings_unclear");
        assert!(found.contains(&breaking), "{version}: {found:?}");
        for (response, old, new) in [(false, &same, &other), (true, &other, &same)] {
            let found = find(response, old, new);
            assert!(
                found.contains(&format!("review {of_a} siblings_unclear")),
                "{version}: {found:?}"
            );
        }
    }
    // The target changes its `type` behind the sibling, which OpenAPI 3.0 may ignore.
    let retyped = |schema: Value| json!({"A": schema});
    let (old, new) = (
        retyped(integer(json!({"maximum": 5}))),
        retyped(string(json!({"maximum": 9}))),
    );
    let beside = a(integer(json!({})));
    let found = verdicts("3.0.3", (&beside, &old), (&beside, &new));
    assert_eq!(found, [format!("review {of_a} siblings_unclear")]);
}

/// The type that is replaced may be that of a reference on the way, and the bound may be
/// in what is referenced from beneath it.
#[test]
fn a_replaced_type_further_away() {
    let chain = |maximum: i64| {
        let mut alias = r("B");
        alias["type"] = json!("number");
        json!({
            "A": alias,
            "B": integer(json!({"maximum": maximum})),
            "Deep": {"type": "object", "properties": {"n": r("Leaf")}},
            "Leaf": integer(json!({"maximum": maximum})),
        })
    };
    for version in BOTH {
        let (five, nine) = (chain(5), chain(9));
        let inline = number(json!({"maximum": 5}));
        let found = verdicts(version, (&inline, &five), (&r("A"), &nine));
        assert_eq!(found, ["review /maximum changed siblings_unclear"]);

        let mut deep = r("Deep");
        deep["type"] = json!(["object", "string"]);
        let mut other = r("Deep");
        other["type"] = json!("object");
        let found = verdicts(version, (&deep, &five), (&other, &nine));
        let leaf = "review component Leaf /maximum changed siblings_unclear";
        assert!(found.contains(&leaf.to_owned()), "{version}: {found:?}");
        // Where no reference that both sides write has anything beside it.
        let inline = json!({"type": "object", "properties": {"n": r("Leaf")}});
        let mut beside = r("Deep");
        beside["type"] = json!(["object", "string"]);
        let found = verdicts(version, (&inline, &five), (&beside, &nine));
        assert!(found.contains(&leaf.to_owned()), "{version}: {found:?}");
        // A use of its own keeps its own verdict.
        let found = verdicts(version, (&r("Leaf"), &five), (&r("Leaf"), &nine));
        assert_eq!(found, ["non_breaking component Leaf /maximum changed"]);
    }
}

/// OpenAPI 3.0 may ignore a bound beside a `$ref` whose target has none.
#[test]
fn a_target_without_the_bound() {
    let target = integer(json!({}));
    let of = |name, versions, old, new, request, response| Beside {
        name,
        versions,
        target: target.clone(),
        old,
        new,
        request,
        response,
    };
    let three = || integer(json!({"minimum": 3}));
    let four = || a(json!({"minimum": 4}));
    check_beside(&[
        // Tightened with the sibling, gone without it.
        of(
            "3.0",
            &["3.0.3"],
            three(),
            four(),
            &["breaking /minimum changed siblings_unclear"][..],
            &["review /minimum changed siblings_unclear"][..],
        ),
        of(
            "3.1",
            &["3.1.0"],
            three(),
            four(),
            &["breaking /minimum changed"],
            &["non_breaking /minimum changed"],
        ),
        // For an integer the same limit, but without the sibling there was none.
        of(
            "respelled, 3.0",
            &["3.0.3"],
            a(json!({"exclusiveMinimum": 2})),
            three(),
            &[
                "review /exclusiveMinimum removed siblings_unclear",
                "review /minimum added refuses_nothing",
            ],
            &[
                "review /exclusiveMinimum removed siblings_unclear",
                "review /minimum added refuses_nothing",
            ],
        ),
        of(
            "respelled, 3.1",
            &["3.1.0"],
            a(json!({"exclusiveMinimum": 2})),
            three(),
            &[],
            &[],
        ),
    ]);
}

/// `exclusiveMinimum: true` beside a `$ref` may be about the target's `minimum`, or about
/// nothing. It may not hide what became of that `minimum`.
#[test]
fn a_modifier_beside_the_limit_of_a_target() {
    let beside = a(json!({"exclusiveMinimum": true}));
    let target = |minimum: i64| json!({"A": number(json!({"minimum": minimum}))});
    for version in BOTH {
        let tightened = verdicts(version, (&beside, &target(3)), (&beside, &target(5)));
        assert_eq!(tightened, ["breaking /minimum changed"]);
        let back = verdicts(version, (&beside, &target(5)), (&beside, &target(3)));
        assert_eq!(back, ["non_breaking /minimum changed"]);
    }
}

/// `null` is no bound, but a `type` beside a `$ref` decides it in the same way.
/// `type: [string, "null"]` is read as `string` with `nullable: true`, and the `type`
/// beside the reference replaced only the first of the two.
#[test]
fn the_null_of_a_target_beside_another_type() {
    let a = |mut beside: Value| {
        beside["$ref"] = r("A")["$ref"].clone();
        beside
    };
    let string = || json!({"type": "string"});
    let of_30 = json!({"type": "string", "nullable": true});
    let of_31 = json!({"type": ["string", "null"]});
    for (version, nullable) in [("3.0.3", &of_30), ("3.1.0", &of_31)] {
        let none = json!({});
        let target = json!({"A": nullable, "Alias": r("A")});
        let check = |old: &Value, new: &Value, lost: &[&str], back: &[&str]| {
            for (old, new, expected) in [(old, new, lost), (new, old, back)] {
                let mut found = verdicts(version, (old, &target), (new, &target));
                // The reference names another component.
                found.retain(|change| !change.ends_with("/$ref changed"));
                assert_eq!(found, expected, "{version}: {old} -> {new}");
            }
        };
        let removed = &["breaking /nullable removed"][..];
        let added = &["non_breaking /nullable added"][..];
        for old in [a(none.clone()), nullable.clone(), r("Alias")] {
            check(&old, &a(string()), removed, added);
        }
        let mut alias = r("Alias");
        alias["type"] = json!("string");
        check(&a(none.clone()), &alias, removed, added);
        // Without `null` on both sides, or with it on both.
        check(&a(string()), &alias, &[], &[]);
        check(&a(string()), &a(string()), &[], &[]);
        let mut same = nullable.clone();
        same["$ref"] = a(none)["$ref"].clone();
        check(&same, &r("A"), &[], &[]);
    }
    // OpenAPI 3.0 does not say whether the `type` counts. When the other side refuses
    // `null`, it may be new.
    let target = json!({"A": of_30});
    let found = verdicts("3.0.3", (&string(), &target), (&a(string()), &target));
    assert_eq!(found, ["non_breaking /nullable added"]);
    let target = json!({"A": of_31});
    let found = verdicts("3.1.0", (&string(), &target), (&a(string()), &target));
    assert_eq!(found, [""; 0]);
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
    // It may say that `minimum` is exclusive, and then 5 is refused.
    rows(&[(
        foreign(json!({"enum": [5, 6]})),
        foreign(json!({"enum": [5, 6], "minimum": 5})),
        &["breaking /minimum added"],
        &["non_breaking /minimum added"],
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
    let cases: [(Value, &[&str], &[&str]); 3] = [
        // 0.5 is accepted now.
        (
            json!({}),
            &[
                "breaking component C /maxLength changed",
                "non_breaking component C /minimum removed",
            ],
            &[
                "non_breaking component C /maxLength changed",
                "review component C /minimum removed",
            ],
        ),
        // Neither limit is stricter than this one.
        (
            json!({"minimum": 3}),
            &["breaking component C /maxLength changed"],
            &["non_breaking component C /maxLength changed"],
        ),
        // The component was not read with this type, so its keywords count one by one.
        (
            json!({"type": "integer"}),
            &[
                "breaking component C /maxLength changed",
                "non_breaking component C /minimum removed",
                "breaking component C /exclusiveMinimum added",
            ],
            &[
                "non_breaking component C /maxLength changed",
                "review component C /minimum removed",
                "non_breaking component C /exclusiveMinimum added",
            ],
        ),
    ];
    for (beside, request, response) in cases {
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

#[test]
fn visible_sibling_bound_still_prevents_union_collapse() {
    let pattern = string(json!({"pattern": "^a"}));
    let expanded = json!({"oneOf": [pattern, string(json!({"pattern": "^ab"}))]});
    for version in BOTH {
        for alias in [false, true] {
            let doc = |schema: &Value| {
                let mut components = json!({"A":schema,"Alias":r("A")});
                if !alias {
                    components.as_object_mut().unwrap().remove("Alias");
                }
                let mut use_site = r(if alias { "Alias" } else { "A" });
                use_site["pattern"] = json!("z$");
                let mut doc = spec(false, &use_site, &components);
                doc["openapi"] = json!(version);
                doc
            };
            // "abz" now matches both branches and is rejected.
            assert_eq!(
                diff(&doc(&pattern), &doc(&expanded), &[]).0,
                Some(3),
                "{version}, alias={alias}"
            );
        }
    }
    let doc = |schema: Value| {
        spec(
            true,
            &a(json!({"pattern":"z$"})),
            &json!({
                "A":schema, "B":{"type":["string","null"],"pattern":"^a"}
            }),
        )
    };
    // null used to match both branches. Now the response can return it.
    let before = doc(json!({"oneOf":[r("B"),{"type":["integer","null"]}]}));
    assert_eq!(diff(&before, &doc(r("B")), &[]).0, Some(3));
}

#[test]
fn visible_sibling_bound_preserves_separate_limits_across_aliases() {
    for version in BOTH {
        for (limit, exclusive) in [
            ("minimum", "exclusiveMinimum"),
            ("maximum", "exclusiveMaximum"),
        ] {
            let mut components =
                json!({"B":number(json!({limit:5})), "A":{"$ref":r("B")["$ref"],exclusive:true}});
            for name in ["A", "Alias"] {
                if name == "Alias" {
                    components["Alias"] = r("A");
                }
                let mut tightened = r(name);
                tightened[exclusive] = json!(5);
                let found = verdicts(version, (&r(name), &components), (&tightened, &components));
                assert!(
                    found.iter().any(|v| v.starts_with("breaking ")),
                    "{version} {name} {limit}: {found:?}"
                );
            }
        }
    }
}
