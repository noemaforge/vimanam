//! Differential oracle: replays `formal/oracle/*.json`, written by the Lean
//! model's `lake exe oracle` (`formal/OracleExport/`), through the real
//! `diff::severity`, `locate`, `under_not` and `diff_values`, and asserts the
//! outputs the Lean definitions computed. Nothing here restates the rule
//! table; a mismatch names the function, the case index and the input. See
//! `formal/README.md`, "Differential oracle".

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::severity::severity_on;
use super::test_support::change;
use super::{
    Acceptance, ChangeKind, ComponentRef, Direction, MoveRule, Severity, ValueChange,
    ValueChangeKind, severity,
};
use super::{Evidence, diff_values, locate, overlap_matters, plain_root_keywords, under_not};
use crate::diff::align::{NoTargets, align_lists};
use crate::diff::value::{Location, schema_position};
use crate::models::OperationSurface;
use crate::report::EndpointRef;

/// Declares `ALL_VARIANTS` (every `ChangeKind` variant's name) and `variant`
/// (a variant's name) from one list, so a name cannot be paired with the
/// wrong arm. `variant` matches exhaustively with no wildcard: a new
/// `ChangeKind` variant does not compile until it is added to the invocation
/// below, and the test then fails until some oracle case rates it, which means
/// adding it to the Lean model's `Change` and `severity`
/// (`formal/VimanamProofs/Severity.lean`) and to the oracle's cases. A name
/// listed twice is an unreachable pattern, which `clippy -D warnings` rejects.
macro_rules! variants {
    ($($name:ident),* $(,)?) => {
        /// Every `ChangeKind` variant's name. The test fails unless the
        /// oracle rates each one at least once.
        const ALL_VARIANTS: &[&str] = &[$(stringify!($name)),*];

        /// The variant's name.
        fn variant(kind: &ChangeKind) -> &'static str {
            match kind {
                $(ChangeKind::$name { .. } => stringify!($name),)*
            }
        }
    };
}

variants!(
    EndpointAdded,
    EndpointRemoved,
    EndpointMoved,
    ParameterAdded,
    ParameterRemoved,
    ParameterRequiredChanged,
    ParameterLocationChanged,
    ParameterSchemaChanged,
    ResponseAdded,
    ResponseRemoved,
    OperationIdChanged,
    DeprecatedChanged,
    SecurityChanged,
    RequestSchemaChanged,
    ResponseSchemaChanged,
    ComponentSchemaChanged,
    RequestMediaTypeAdded,
    RequestMediaTypeRemoved,
    ResponseMediaTypeAdded,
    ResponseMediaTypeRemoved,
);

/// `diff::severity` on `kind`, recording which variant was rated.
fn rate(kind: ChangeKind, seen: &mut BTreeSet<&'static str>) -> Severity {
    seen.insert(variant(&kind));
    severity(&change(kind))
}

fn oracle_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("formal/oracle")
}

fn load(name: &str) -> Value {
    let path = oracle_dir().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn severity_name(severity: Severity) -> &'static str {
    match severity {
        Severity::Breaking => "breaking",
        Severity::NonBreaking => "non_breaking",
        Severity::Review => "review",
    }
}

fn location_name(location: Location) -> &'static str {
    match location {
        Location::Type => "type",
        Location::RequiredElement => "required_element",
        Location::EnumElement => "enum_element",
        Location::Enum => "enum",
        Location::Property => "property",
        Location::AdditionalProperties => "additional_properties",
        Location::Nullable => "nullable",
        Location::Const => "const",
        Location::Alternative => "alternative",
        Location::Conjunct => "conjunct",
        Location::Bound => "bound",
        Location::Other => "other",
    }
}

/// The model's `Val`: `other` is any value the table cannot tell apart.
fn value(name: &Value) -> Value {
    match name.as_str().expect("value name") {
        "true" => json!(true),
        "false" => json!(false),
        "null" => Value::Null,
        "other" => json!("x"),
        // The assertion-class spellings (#167): an object accepted for *any*
        // and for *never* must classify like its boolean counterpart.
        "empty_object" => json!({}),
        "annotation_only_object" => json!({"default": 5}),
        "not_empty" => json!({"not": {}}),
        "not_true" => json!({"not": true}),
        "null_only" => json!({"type": "null"}),
        "null_too" => json!({"type": "string", "nullable": true}),
        other => panic!("unknown value {other}"),
    }
}

fn kind(input: &Value) -> ValueChangeKind {
    let parts = input.as_array().expect("kind array");
    match parts[0].as_str().expect("kind tag") {
        "added" => ValueChangeKind::Added(value(&parts[1])),
        "removed" => ValueChangeKind::Removed(value(&parts[1])),
        "changed" => ValueChangeKind::Changed {
            old: value(&parts[1]),
            new: value(&parts[2]),
        },
        // The value of a `type` keyword or of a `multipleOf` as the document wrote it.
        "retyped" => ValueChangeKind::Changed {
            old: parts[1].clone(),
            new: parts[2].clone(),
        },
        other => panic!("unknown kind {other}"),
    }
}

fn kind_tag(kind: &ValueChangeKind) -> &'static str {
    match kind {
        ValueChangeKind::Added(_) => "added",
        ValueChangeKind::Removed(_) => "removed",
        ValueChangeKind::Changed { .. } => "changed",
    }
}

/// The model's pointer (its tokens) as the Rust's JSON pointer. The oracle's
/// instantiation is that no token needs RFC 6901 escaping.
fn pointer(input: &Value) -> String {
    let tokens: Vec<&str> = input
        .as_array()
        .expect("pointer array")
        .iter()
        .map(|token| token.as_str().expect("pointer token"))
        .collect();
    for token in &tokens {
        assert!(
            !token.contains('~') && !token.contains('/'),
            "the oracle's instantiation does not hold: token {token:?} needs escaping"
        );
    }
    tokens.iter().map(|token| format!("/{token}")).collect()
}

fn structural(input: &Value) -> ChangeKind {
    let parts = input.as_array().expect("change array");
    let flag = |index: usize| parts[index].as_bool().expect("flag");
    let present = |index: usize| flag(index).then(|| "op".to_string());
    let name = || "p".to_string();
    let location = || "query".to_string();
    match parts[0].as_str().expect("change tag") {
        "endpoint_added" => ChangeKind::EndpointAdded,
        "endpoint_removed" => ChangeKind::EndpointRemoved {
            was_deprecated: flag(1),
        },
        "endpoint_moved" => ChangeKind::EndpointMoved {
            from: EndpointRef {
                method: "GET".into(),
                path: "/old".into(),
                surface: crate::models::OperationSurface::Path,
            },
            matched_by: MoveRule::OperationId,
            old_operation_id: Some("op".into()),
            new_operation_id: Some("op".into()),
        },
        "parameter_added" => ChangeKind::ParameterAdded {
            name: name(),
            location: location(),
            required: flag(1),
        },
        "parameter_removed" => ChangeKind::ParameterRemoved {
            name: name(),
            location: location(),
        },
        "parameter_required_changed" => ChangeKind::ParameterRequiredChanged {
            name: name(),
            location: location(),
            now_required: flag(1),
        },
        "parameter_location_changed" => ChangeKind::ParameterLocationChanged {
            name: name(),
            old_location: "query".into(),
            new_location: "header".into(),
        },
        "response_added" => ChangeKind::ResponseAdded {
            status: "200".into(),
        },
        "response_removed" => ChangeKind::ResponseRemoved {
            status: "200".into(),
        },
        "operation_id_changed" => ChangeKind::OperationIdChanged {
            old: present(1),
            new: present(2),
        },
        "deprecated_changed" => ChangeKind::DeprecatedChanged { now: flag(1) },
        "request_media_type_added" => ChangeKind::RequestMediaTypeAdded {
            media_type: "application/xml".into(),
        },
        "request_media_type_removed" => ChangeKind::RequestMediaTypeRemoved {
            media_type: "application/xml".into(),
        },
        "response_media_type_added" => ChangeKind::ResponseMediaTypeAdded {
            status: "200".into(),
            media_type: "application/xml".into(),
        },
        "response_media_type_removed" => ChangeKind::ResponseMediaTypeRemoved {
            status: "200".into(),
            media_type: "application/xml".into(),
        },
        "security_changed" => {
            let acceptance = |index: usize| match parts[index].as_str().expect("acceptance") {
                "refused" => Acceptance::Refused,
                "unclear" => Acceptance::Unclear,
                "accepted" => Acceptance::Accepted,
                other => panic!("unknown acceptance {other}"),
            };
            ChangeKind::SecurityChanged {
                change: super::security::SecurityChange::rated(acceptance(1), acceptance(2)),
                inherited: flag(3),
            }
        }
        other => panic!("unknown change {other}"),
    }
}

/// The path of the operation that a `Security.json` case does not compare.
#[cfg(feature = "openapi")]
pub(super) const ELSEWHERE: &str = "/elsewhere";

/// The document one side of a `Security.json` case stands for: an operation
/// without anything but its `security`, and [`ELSEWHERE`] with the names that
/// the rest of the document uses.
#[cfg(feature = "openapi")]
pub(super) fn security_document(
    surface: OperationSurface,
    side: &Value,
) -> crate::ApiDocumentation {
    let mut operation = json!({"responses": {}});
    let mut spec = json!({
        "openapi": "3.1.0",
        "info": {"title": "T", "version": "1"},
        "components": {"securitySchemes": side["schemes"]},
    });
    if !side["operation"].is_null() {
        operation["security"] = side["operation"].clone();
    }
    if !side["document"].is_null() {
        spec["security"] = side["document"].clone();
    }
    let elsewhere = json!({"get": {"responses": {}, "security": side["elsewhere"]}});
    spec["paths"] = json!({ELSEWHERE: elsewhere});
    match surface {
        OperationSurface::Path => spec["paths"]["/x"] = json!({"get": operation}),
        OperationSurface::Webhook => spec["webhooks"] = json!({"x": {"post": operation}}),
    }
    crate::parse_openapi_bytes(&serde_json::to_vec(&spec).unwrap(), "json", None).unwrap()
}

pub(super) fn surface(name: &Value) -> OperationSurface {
    match name.as_str().expect("surface") {
        "path" => OperationSurface::Path,
        "webhook" => OperationSurface::Webhook,
        other => panic!("unknown surface {other}"),
    }
}

fn schema_change(rust: &str, pointer: String, kind: ValueChangeKind) -> ChangeKind {
    let change = ValueChange::new(pointer, kind);
    match rust {
        "diff::severity(RequestSchemaChanged)" => ChangeKind::RequestSchemaChanged {
            media_type: None,
            change,
            fail_closed: None,
        },
        "diff::severity(ParameterSchemaChanged)" => ChangeKind::ParameterSchemaChanged {
            name: "p".into(),
            location: "query".into(),
            change,
            fail_closed: None,
        },
        "diff::severity(ResponseSchemaChanged)" => ChangeKind::ResponseSchemaChanged {
            media_type: None,
            status: "200".into(),
            change,
            fail_closed: None,
        },
        other => panic!("no replay for {other}"),
    }
}

fn enum_schema(members: &Value) -> Value {
    if members.is_null() {
        json!({})
    } else {
        json!({ "enum": members })
    }
}

/// The verdicts of one schema change in a request and in a response, each the same
/// for a component's change.
fn rate_schema(change: &ValueChange, seen: &mut BTreeSet<&'static str>) -> [&'static str; 2] {
    let request = ChangeKind::RequestSchemaChanged {
        media_type: None,
        change: change.clone(),
        fail_closed: None,
    };
    let response = ChangeKind::ResponseSchemaChanged {
        media_type: None,
        status: "200".into(),
        change: change.clone(),
        fail_closed: None,
    };
    [
        (Direction::Request, request),
        (Direction::Response, response),
    ]
    .map(|(direction, kind)| {
        let component = ChangeKind::ComponentSchemaChanged {
            component: ComponentRef {
                old: "Widget".into(),
                new: "Widget".into(),
            },
            direction,
            change: change.clone(),
            negated: false,
            fail_closed: None,
            uses: Vec::new(),
        };
        let severity = rate(kind, seen);
        assert_eq!(rate(component, seen), severity, "{change:?}");
        severity_name(severity)
    })
}

/// Replays one function's cases; returns the mismatches.
fn replay(rust: &str, cases: &[Value], seen: &mut BTreeSet<&'static str>) -> Vec<String> {
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let input = &case["input"];
        let expected = &case["output"];
        let actual = match rust {
            "contract::named_type_severity" => {
                use crate::contract::Severity as S;
                let values = input
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| match v.as_str().unwrap() {
                        "breaking" => S::Breaking,
                        "non_breaking" => S::NonBreaking,
                        "review" => S::Review,
                        other => panic!("unknown severity {other}"),
                    });
                json!(match crate::contract::named_type_severity(values) {
                    S::Breaking => "breaking",
                    S::NonBreaking => "non_breaking",
                    S::Review => "review",
                })
            }
            "diff::value::locate, diff::value::under_not, diff::value::schema_position" => {
                let pointer = pointer(input);
                json!([
                    location_name(locate(&pointer)),
                    under_not(&pointer),
                    schema_position(&pointer)
                ])
            }
            "diff::severity(structural ChangeKind)" => {
                json!(severity_name(rate(structural(input), seen)))
            }
            "diff::severity and diff::overlap_matters with evidence" => {
                let holds = |index: usize| input[2][index].as_bool().expect("evidence");
                let mut change = ValueChange::new(pointer(&input[0]), kind(&input[1]));
                change.evidence = Evidence {
                    may_overlap: holds(0),
                    null_on_both_sides: holds(1),
                    declares_properties: holds(2),
                    accepts_null: holds(3),
                    feeds_unevaluated: holds(4),
                    asserts_nothing: holds(5),
                    siblings_unclear: holds(6),
                    ..Evidence::default()
                };
                let [request, response] = rate_schema(&change, seen);
                json!([request, response, overlap_matters(&change)])
            }
            "diff::severity on a type keyword" => {
                let kind = ValueChangeKind::Changed {
                    old: input[0].clone(),
                    new: input[1].clone(),
                };
                json!(rate_schema(&ValueChange::new("/type", kind), seen))
            }
            "diff::value::diff_values on an enum keyword" => {
                let mut out = Vec::new();
                diff_values(
                    &enum_schema(&input[0]),
                    &enum_schema(&input[1]),
                    &mut String::new(),
                    &mut out,
                );
                Value::Array(
                    out.into_iter()
                        .map(|value_change| {
                            let tag = kind_tag(&value_change.kind);
                            let request = rate(
                                ChangeKind::RequestSchemaChanged {
                                    media_type: None,
                                    change: value_change.clone(),
                                    fail_closed: None,
                                },
                                seen,
                            );
                            let response = rate(
                                ChangeKind::ResponseSchemaChanged {
                                    media_type: None,
                                    status: "200".into(),
                                    change: value_change.clone(),
                                    fail_closed: None,
                                },
                                seen,
                            );
                            json!([
                                value_change.pointer,
                                [tag, "other"],
                                severity_name(request),
                                severity_name(response)
                            ])
                        })
                        .collect(),
                )
            }
            "diff::value::diff_values on enum and const"
            | "diff::value::diff_values on the nullable keyword" => {
                let nullable_only = rust.ends_with("nullable keyword");
                let mut out = Vec::new();
                let [old, new] = [0, 1].map(|side| input[side].as_object().expect("schema"));
                let none = NoTargets::default();
                let (old, new) = align_lists(old, new, (&none, &none));
                let [old, new] = [old, new].map(|side| Value::Object(side.into_owned()));
                diff_values(&old, &new, &mut String::new(), &mut out);
                if nullable_only {
                    // The model reports `nullable`, then the `oneOf` keyword or its
                    // `null` member, which comes first.
                    let modelled = ["/nullable", "/oneOf", "/oneOf/0"];
                    out.retain(|change| modelled.contains(&change.pointer.as_str()));
                    out.sort_by_key(|change| change.pointer != "/nullable");
                }
                Value::Array(
                    out.into_iter()
                        .map(|value_change| {
                            let request = rate(
                                ChangeKind::RequestSchemaChanged {
                                    media_type: None,
                                    change: value_change.clone(),
                                    fail_closed: None,
                                },
                                seen,
                            );
                            let response = rate(
                                ChangeKind::ResponseSchemaChanged {
                                    media_type: None,
                                    status: "200".into(),
                                    change: value_change.clone(),
                                    fail_closed: None,
                                },
                                seen,
                            );
                            json!([
                                value_change.pointer,
                                kind_tag(&value_change.kind),
                                severity_name(request),
                                severity_name(response)
                            ])
                        })
                        .collect(),
                )
            }
            "diff::bounds::Bounds" => {
                let mut out = Vec::new();
                diff_values(&input[0], &input[1], &mut String::new(), &mut out);
                // The records of the rules that do not apply are none.
                let voided = plain_root_keywords(&input[0], &input[1]).unwrap_or(out.clone());
                let mut reported = |mut records: Vec<ValueChange>| {
                    records.retain(|change| locate(&change.pointer) == Location::Bound);
                    records.sort_by(|a, b| a.pointer.cmp(&b.pointer));
                    let rated = records.iter().map(|change| {
                        let [request, response] = rate_schema(change, seen);
                        let held = change.evidence.findings().into_iter();
                        let mut held = held.filter(|(_, _, holds)| *holds);
                        let finding = held.next().map_or("none", |(name, ..)| name);
                        assert!(held.next().is_none(), "{change:?}");
                        json!([
                            change.pointer,
                            kind_tag(&change.kind),
                            request,
                            response,
                            finding
                        ])
                    });
                    Value::Array(rated.collect())
                };
                json!([reported(out), reported(voided)])
            }
            "diff::severity(ComponentSchemaChanged)" => {
                let direction = match input[0].as_str().expect("direction") {
                    "request" => Direction::Request,
                    "response" => Direction::Response,
                    other => panic!("unknown direction {other}"),
                };
                let kind = ChangeKind::ComponentSchemaChanged {
                    component: ComponentRef {
                        old: "Widget".into(),
                        new: "Widget".into(),
                    },
                    direction,
                    change: ValueChange::new(pointer(&input[2]), kind(&input[3])),
                    negated: input[1].as_bool().expect("negated"),
                    fail_closed: input[4]
                        .as_bool()
                        .expect("unparsed")
                        .then_some(super::FailClosed::UnparsedDefinition),
                    uses: Vec::new(),
                };
                json!(severity_name(rate(kind, seen)))
            }
            // Without the parser there is no document to compare.
            #[cfg(not(feature = "openapi"))]
            "diff::diff on an operation's security" => expected.clone(),
            #[cfg(feature = "openapi")]
            "diff::diff on an operation's security" => {
                let surface = surface(&input[0]);
                let [old, new] = [1, 2].map(|side| security_document(surface, &input[side]));
                let mut changes = crate::diff::diff(&old, &new).changes;
                changes.retain(|change| change.endpoint.path != ELSEWHERE);
                let rated = |change: &crate::diff::Change| {
                    assert_eq!(variant(&change.kind), "SecurityChanged");
                    severity_name(severity(change))
                };
                assert!(changes.len() <= 1, "{input}: {changes:?}");
                json!(changes.first().map(rated))
            }
            "diff::severity_on" => {
                let surface = surface(&input[0]);
                let body = &input[1];
                let tag = body[0].as_str().expect("change tag");
                let kind = match tag {
                    "parameter_schema_changed"
                    | "request_schema_changed"
                    | "response_schema_changed" => {
                        let pointer = pointer(&body[1]);
                        let value_change = ValueChange::new(pointer, kind(&body[2]));
                        match tag {
                            "parameter_schema_changed" => ChangeKind::ParameterSchemaChanged {
                                name: "p".into(),
                                location: "query".into(),
                                change: value_change,
                                fail_closed: None,
                            },
                            "request_schema_changed" => ChangeKind::RequestSchemaChanged {
                                media_type: None,
                                change: value_change,
                                fail_closed: None,
                            },
                            _ => ChangeKind::ResponseSchemaChanged {
                                media_type: None,
                                status: "200".into(),
                                change: value_change,
                                fail_closed: None,
                            },
                        }
                    }
                    _ => structural(body),
                };
                let change = change(kind);
                json!(severity_name(severity_on(surface, &change)))
            }
            _ => {
                let kind = schema_change(rust, pointer(&input[0]), kind(&input[1]));
                json!(severity_name(rate(kind, seen)))
            }
        };
        if &actual != expected {
            failures.push(format!(
                "{rust} case {index}: input {input}, Lean {expected}, Rust {actual}"
            ));
        }
    }
    failures
}

#[test]
fn oracle() {
    let replayed = ["Severity.json", "Security.json"];
    // Replayed by contract::protobuf::formal_oracle, and by the removal
    // policy's CLI harness and cli::removal_policy::tests, respectively.
    let elsewhere = ["Protobuf.json", "Removal.json"];
    let dir = oracle_dir();
    if !dir.is_dir() {
        // A packaged crate may leave formal/ out; the repository always has it,
        // so in CI a missing directory is a failure, not a skip.
        let in_ci = std::env::var("CI")
            .is_ok_and(|value| value.eq_ignore_ascii_case("true") || value == "1");
        assert!(
            !in_ci,
            "{} does not exist; the formal oracle replay cannot be skipped in CI",
            dir.display()
        );
        eprintln!(
            "skipping the formal oracle replay: {} does not exist",
            dir.display()
        );
        return;
    }
    let mut present: Vec<String> = std::fs::read_dir(&dir)
        .expect("formal/oracle")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.ends_with(".json"))
        .collect();
    present.sort();
    let mut expected: Vec<&str> = replayed.iter().chain(&elsewhere).copied().collect();
    expected.sort();
    assert_eq!(
        present, expected,
        "every formal/oracle/*.json file needs a registered replay"
    );

    let mut failures = Vec::new();
    let mut total = 0;
    let mut seen = BTreeSet::new();
    for file in replayed {
        let vectors = load(file);
        for function in vectors["functions"].as_array().expect("functions") {
            let rust = function["rust"].as_str().expect("rust name");
            let cases = function["cases"].as_array().expect("cases");
            assert!(!cases.is_empty(), "{file}: {rust} has no cases");
            total += cases.len();
            failures.extend(
                replay(rust, cases, &mut seen)
                    .into_iter()
                    .map(|f| format!("{file}: {f}")),
            );
        }
    }
    let unrated: Vec<&str> = ALL_VARIANTS
        .iter()
        .copied()
        .filter(|name| !seen.contains(name))
        .collect();
    assert!(
        unrated.is_empty(),
        "no oracle case rates these ChangeKind variants: {unrated:?}"
    );
    assert!(
        failures.is_empty(),
        "{} of {total} oracle cases disagree with the Lean model:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
