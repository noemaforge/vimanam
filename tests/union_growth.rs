//! How much memory `diff` takes for the members of `allOf`, `anyOf` and `oneOf`, and for
//! bounds beside references, in every format (review of #287 and #288).
//!
//! What a member says is often behind a reference, which many properties and
//! members share: read anew for each of them, a small document takes minutes.
#![cfg(feature = "cli")]

mod growth;

use growth::{ALONE, FORMATS, cost};
use serde_json::{Map, Value, json};

/// A document with `schema` in a request body.
fn document(schema: &Value, components: Value) -> String {
    json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "paths": {"/a": {"post": {
            "requestBody": {"content": {"application/json": {"schema": schema}}},
            "responses": {},
        }}},
        "components": {"schemas": components},
    })
    .to_string()
}

fn r(name: &str) -> Value {
    json!({"$ref": format!("#/components/schemas/{name}")})
}

/// Files of three times the size take about three times the memory.
#[test]
fn memory_grows_with_the_files_in_every_format() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    type Shape = fn(usize) -> (String, String);
    let shapes: [(&str, Shape); 9] = [
        ("properties that share an enumeration", |n| {
            let shared = json!({"E": {"enum": (0..2 * n).collect::<Vec<_>>()}});
            let properties: Map<String, Value> =
                (0..n).map(|i| (format!("p{i}"), r("E"))).collect();
            let member = json!({"type": "object", "properties": properties});
            (
                document(
                    &json!({"oneOf": [member, {"type": "string"}]}),
                    shared.clone(),
                ),
                document(
                    &json!({"oneOf": [member, {"type": "string"}, {"type": "boolean"}]}),
                    shared,
                ),
            )
        }),
        ("members that share an enumeration", |n| {
            let shared = json!({"E": {"enum": (0..2 * n).collect::<Vec<_>>()}});
            let mut members: Vec<Value> = (0..n)
                .map(|i| json!({"required": ["k"], "properties": {"k": {"const": i}, "c": r("E")}}))
                .collect();
            let old = document(&json!({"oneOf": members}), shared.clone());
            members.push(json!({"type": "boolean"}));
            (old, document(&json!({"oneOf": members}), shared))
        }),
        ("members that gain properties of any type", |n| {
            let side = |names: &[&str]| {
                let properties: Map<String, Value> = names
                    .iter()
                    .map(|name| (name.to_string(), json!({})))
                    .collect();
                let members = vec![json!({"properties": properties}); n];
                document(&r("U"), json!({"U": {"oneOf": members}}))
            };
            (side(&["a"]), side(&["a", "b", "c", "d"]))
        }),
        ("members that accept null through one schema", |n| {
            let values: Vec<Value> = (0..n)
                .map(|i| json!({"title": i.to_string(), "type": "null"}))
                .collect();
            let shared = json!({"N": {"anyOf": values}});
            let old = json!({"anyOf": [{"type": "string"}]});
            let mut members = vec![json!({"type": "string"})];
            members.extend((0..n).map(|i| json!({"anyOf": [r("N"), {"const": i}]})));
            (
                document(&old, shared.clone()),
                document(&json!({"anyOf": members}), shared),
            )
        }),
        ("members of allOf that say much through one schema", |n| {
            let parts: Vec<Value> = (0..n)
                .map(|i| json!({"if": {}, "then": {"required": [i.to_string()]}}))
                .collect();
            let shared = json!({"P": {"allOf": parts}});
            let schema =
                |members: &[Value]| json!({"allOf": members, "unevaluatedProperties": false});
            let members: Vec<Value> = (0..n)
                .map(|i| json!({"allOf": [r("P")], "minProperties": i}))
                .collect();
            (
                document(&schema(&members), shared.clone()),
                document(&schema(&[]), shared),
            )
        }),
        ("members of allOf that refer to one annotated schema", |n| {
            let extensions = (0..10 * n).map(|i| (format!("x-{i}"), json!(i)));
            let shared = json!({"X": extensions.collect::<Map<_, _>>()});
            let members: Vec<Value> = (0..n)
                .map(|i| json!({"$ref": "#/components/schemas/X", "title": i.to_string()}))
                .collect();
            (
                document(&json!({"allOf": members}), shared.clone()),
                document(&json!({"allOf": [{"minLength": 1}]}), shared),
            )
        }),
        ("another enumeration beside each of them (#284)", |n| {
            let shared = json!({"E": {"enum": (0..2 * n).collect::<Vec<_>>()}});
            let side = |more: usize| {
                let property = |i| {
                    let mut schema = r("E");
                    schema["enum"] = json!([i, i + 1 + more]);
                    schema["minimum"] = json!(i + more);
                    (format!("p{i}"), schema)
                };
                let properties: Map<String, Value> = (0..n).map(property).collect();
                document(&json!({"properties": properties}), shared.clone())
            };
            (side(0), side(1))
        }),
        ("bounds beside references to one enumeration (#284)", |n| {
            let shared = json!({"E": {"enum": (0..2 * n).collect::<Vec<_>>()}});
            let side = |more: usize| {
                let property = |i| {
                    let mut schema = r("E");
                    schema["minimum"] = json!(i + more);
                    (format!("p{i}"), schema)
                };
                let properties: Map<String, Value> = (0..n).map(property).collect();
                document(&json!({"properties": properties}), shared.clone())
            };
            (side(0), side(1))
        }),
        ("members that refer to one schema with a long title", |n| {
            let shared = json!({"X": {"title": "t".repeat(30 * n), "type": "string"}});
            let members: Vec<Value> = (0..n)
                .map(|i| json!({"$ref": "#/components/schemas/X", "minLength": i}))
                .collect();
            (
                document(&json!({"oneOf": members}), shared.clone()),
                document(&json!({"oneOf": [{"type": "integer"}]}), shared),
            )
        }),
    ];
    const SIZES: [usize; 2] = [300, 900];
    let mut wrong = Vec::new();
    for (name, shape) in shapes {
        let [small, large] = SIZES.map(shape);
        // One size times the other would be over it by more than half.
        let most = 1.3 * SIZES[1] as f64 / SIZES[0] as f64;
        for format in FORMATS {
            // There and back again.
            for back in [false, true] {
                let turned = |(old, new): &(String, String)| {
                    let (old, new) = if back { (new, old) } else { (old, new) };
                    cost(old, new, format)
                };
                let (few, many) = (turned(&small), turned(&large));
                let ratio = |few: usize, many: usize| many as f64 / few as f64;
                let ratios = [
                    ratio(few.allocated, many.allocated),
                    ratio(few.peak, many.peak),
                    ratio(few.written, many.written),
                ];
                if ratios.iter().any(|ratio| *ratio >= most) {
                    wrong.push(format!("{name}, back: {back}, {format:?}: {ratios:.1?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `nullable: false` beside a `$ref` is left out of the comparison. Leaving it out
/// must not copy what is beneath, once more at each level (third review of #287).
#[test]
fn what_says_nothing_beside_a_reference_is_not_paid_for() {
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    const LEVELS: usize = 40;
    let nested = |keyword: &str, min_length: usize, idle: bool| {
        let leaf = json!({"default": vec![json!({"a": 0}); 1000], "minLength": min_length});
        let schema = (0..LEVELS).fold(leaf, |inner, _| {
            let mut outer = r("X");
            outer[keyword] = json!([inner]);
            if idle {
                outer["nullable"] = json!(false);
            }
            outer
        });
        document(&schema, json!({"X": {"type": "string"}}))
    };
    let mut wrong = Vec::new();
    for keyword in ["anyOf", "oneOf", "allOf"] {
        for format in FORMATS {
            let [with, without] = [true, false].map(|idle| {
                let [old, new] = [1, 2].map(|length| nested(keyword, length, idle));
                cost(&old, &new, format)
            });
            let ratio = |with: usize, without: usize| with as f64 / without as f64;
            let ratios = [
                ratio(with.allocated, without.allocated),
                ratio(with.peak, without.peak),
            ];
            if ratios.iter().any(|ratio| *ratio >= 1.1) {
                wrong.push(format!("{keyword}, {format:?}: {ratios:.2?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
